//! The lock screen: an `ext-session-lock-v1` client.
//!
//! Each monitor gets a lock surface showing the live wallpaper (WE's
//! buffers from the engine's frame feed, lock/feed.rs, attached as they
//! are), a dimming layer, and the panel (lock/ui.rs) as subsurfaces. With no
//! engine (or the desktop stage) the background is a still picture: the
//! wallpaper's preview, else the adapter's (Omarchy: the theme background),
//! else the theme's background color.
//!
//! Safety rules this follows (see docs/LOCKSCREEN.md):
//! - only the wallpaper is ever shown: frames come from WE's windows, never
//!   from an output capture;
//! - PAM runs on its own thread, so a slow check (PAM sleeps after a wrong
//!   password) never blocks typing or drawing; the fingerprint, when the
//!   adapter has a service for it, on another (pam_fprintd blocks until a
//!   finger touches the reader), so either unlocks;
//! - the panel's power buttons (power.rs) only act on a second click.
//! - the compositor keeps the session locked if this process dies; the
//!   session only unlocks through `unlock_and_destroy` after PAM succeeded.

use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_compositor::WlCompositor,
    wl_keyboard::{self, WlKeyboard},
    wl_output::{self, WlOutput},
    wl_pointer::{self, WlPointer},
    wl_region::WlRegion,
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, Capability, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    zwlr_output_power_v1::{self, ZwlrOutputPowerV1},
};
use xkbcommon::xkb;

use super::adapter::LockAdapter;
use super::feed::{FeedClient, FeedEvent, FeedFrame};
use super::power;
use super::ui::{self, Panel, PanelState, Status};
use crate::stage::PointerInput;

/// How often a missing engine is looked for again.
const FEED_RETRY: Duration = Duration::from_secs(2);
/// Dimming over the wallpaper (alpha of black), so the panel reads well.
const DIM_ALPHA: u8 = 0x50;
/// Longest still picture kept (wider ones are downscaled once).
const STILL_MAX: u32 = 3840;
/// How long a power button waits for its confirming click.
const ARM_FOR: Duration = Duration::from_secs(4);
/// A fingerprint attempt that ends this fast never reached a finger (the
/// reader is busy or gone, pam_fprintd's "no devices"); after
/// [`FINGER_GIVE_UP`] of those in a row the lock stops trying. A normal
/// attempt ends when a finger was read or after pam_fprintd's own timeout.
const FINGER_FAST: Duration = Duration::from_secs(3);
const FINGER_GIVE_UP: u32 = 5;
/// After a finger that did not match, before the next attempt.
const FINGER_MISS_PAUSE: Duration = Duration::from_millis(1500);
/// What the panel says while the fingerprint is armed.
const FINGER_HINT: &str = "Or touch the fingerprint reader";
/// How often a running attempt checks whether the reader should rest.
const FINGER_POLL: Duration = Duration::from_millis(200);
/// How often a resting reader checks whether it may go on.
const FINGER_REST_CHECK: Duration = Duration::from_millis(500);
/// How often logind is asked about the lid.
const LID_CHECK: Duration = Duration::from_secs(1);

/// What the fingerprint thread reports.
enum Finger {
    /// pam_fprintd's message ("Place your finger...", "Failed to match").
    Message(String),
    Matched,
    /// The reader is unavailable: the panel stops mentioning it.
    GaveUp,
    /// The reader rests (lid closed, displays off): not mentioned meanwhile.
    Resting,
}

/// Key repeat, client-side as Wayland wants it: after `delay` a held key
/// repeats `rate` times a second (the compositor's `repeat_info`; until it
/// says, the common 25/s after 600 ms).
#[derive(Debug, Clone, PartialEq)]
struct Repeat {
    rate: u32,
    delay: Duration,
    /// The held key and when it fires next.
    held: Option<(u32, Instant)>,
}

impl Default for Repeat {
    fn default() -> Self {
        Repeat {
            rate: 25,
            delay: Duration::from_millis(600),
            held: None,
        }
    }
}

impl Repeat {
    fn set(&mut self, rate: i32, delay_ms: i32) {
        self.rate = rate.max(0) as u32;
        self.delay = Duration::from_millis(delay_ms.max(0) as u64);
        if self.rate == 0 {
            self.held = None;
        }
    }

    fn press(&mut self, key: u32, now: Instant) {
        self.held = (self.rate > 0).then_some((key, now + self.delay));
    }

    fn release(&mut self, key: u32) {
        if self.held.is_some_and(|(k, _)| k == key) {
            self.held = None;
        }
    }

    /// When the next repeat is due.
    fn next(&self) -> Option<Instant> {
        self.held.map(|(_, t)| t)
    }

    /// The key to repeat now, if one is due (and schedules the next).
    fn due(&mut self, now: Instant) -> Option<u32> {
        let (key, at) = self.held?;
        if now < at {
            return None;
        }
        // one repeat per call: a stalled loop does not burst
        let interval = Duration::from_secs(1) / self.rate.max(1);
        self.held = Some((key, now + interval));
        Some(key)
    }
}

/// The typed password; zeroed when cleared or dropped.
#[derive(Default)]
struct Secret(Vec<u8>);

impl Secret {
    fn push(&mut self, s: &str) {
        self.0.extend_from_slice(s.as_bytes());
    }
    fn pop(&mut self) {
        // drop the last UTF-8 character
        while let Some(b) = self.0.pop() {
            if b & 0xC0 != 0x80 {
                break;
            }
        }
    }
    fn chars(&self) -> usize {
        self.0.iter().filter(|b| *b & 0xC0 != 0x80).count()
    }
    fn clear(&mut self) {
        self.0.fill(0);
        self.0.clear();
    }
    fn take(&mut self) -> Vec<u8> {
        let copy = self.0.clone();
        self.clear();
        copy
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A frame buffer imported from the feed.
struct LiveBuf {
    id: u64,
    key: u64,
    buffer: WlBuffer,
    on_screen: bool,
    /// The engine destroyed it: drop once the compositor releases it.
    gone: bool,
}

/// What a wl_buffer is, for its release event.
#[derive(Clone, Copy)]
enum BufKind {
    /// A live frame (its id in some output's `live`).
    Live(u64),
    /// A panel buffer: destroyed when released.
    Panel,
    /// The still picture / dim layer: shared, kept.
    Static,
}

struct Out {
    /// The wl_output's registry name.
    global: u32,
    output: WlOutput,
    name: String,
    /// Current mode in pixels.
    mode: (u32, u32),
    surface: Option<WlSurface>,
    lock_surface: Option<ExtSessionLockSurfaceV1>,
    viewport: Option<WpViewport>,
    dim: Option<(WlSurface, WlSubsurface, WpViewport)>,
    panel: Option<(WlSurface, WlSubsurface, WpViewport)>,
    /// Logical size from the lock surface's configure.
    size: (u32, u32),
    configured: bool,
    live: Vec<LiveBuf>,
    showing_live: bool,
    /// Where the panel sits on the lock surface (logical pixels); None
    /// while it shows on another monitor.
    panel_at: Option<(i32, i32)>,
    /// The compositor blurs what is behind the panel (its card).
    blur: Option<ExtBackgroundEffectSurfaceV1>,
    /// The display's power (wlr-output-power-management), on until told.
    dpms: Option<ZwlrOutputPowerV1>,
    powered: bool,
}

/// The still picture: an shm buffer at the image's size, cropped to each
/// monitor by its viewport.
struct Still {
    buffer: WlBuffer,
    size: (u32, u32),
}

struct State {
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
    shm: WlShm,
    viewporter: WpViewporter,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    lock_mgr: ExtSessionLockManagerV1,
    lock: Option<ExtSessionLockV1>,
    locked: bool,
    finished: bool,
    outputs: Vec<Out>,
    /// Bound for its keyboard (kept for the connection's lifetime).
    _seat: Option<WlSeat>,
    keyboard: Option<WlKeyboard>,
    /// The pointer: over the wallpaper it goes to the engine (feed.rs), so
    /// wallpapers that follow the cursor do here too; over the panel it
    /// does not.
    pointer: Option<WlPointer>,
    cursor_shape: Option<WpCursorShapeManagerV1>,
    cursor_device: Option<WpCursorShapeDeviceV1>,
    /// The monitor (name, logical size) whose wallpaper the pointer is over.
    pointer_on: Option<(String, (u32, u32))>,
    xkb_ctx: xkb::Context,
    xkb: Option<xkb::State>,
    password: Secret,
    status: Status,
    caps_lock: bool,
    panel: Panel,
    panel_dirty: bool,
    still: Option<Still>,
    dim: Option<WlBuffer>,
    feed: Option<FeedClient>,
    next_id: u64,
    /// The password to check, handed to the PAM thread.
    submit: Option<Vec<u8>>,
    repeat: Repeat,
    /// Whose session this is (the field's placeholder).
    user: Option<String>,
    /// The fingerprint's line on the panel (None: no fingerprint).
    finger: Option<String>,
    /// What logind lets us do from here (power.rs).
    power: Vec<power::Action>,
    /// The surface the pointer is over.
    pointer_surface: Option<WlSurface>,
    /// The pointer is over a panel, at these panel coordinates.
    pointer_panel: Option<(f64, f64)>,
    /// The power button under the pointer.
    power_hover: Option<usize>,
    /// The power button clicked once, until when it waits for the second.
    power_armed: Option<(usize, Instant)>,
    /// A power button confirmed: the loop carries it out.
    power_go: Option<power::Action>,
    /// The monitor showing the panel (wl_output global): where the keyboard
    /// focus started, then where the pointer last went. Others show only
    /// the wallpaper.
    panel_on: Option<u32>,
    /// ext-background-effect, and whether it can blur.
    background_effect: Option<ExtBackgroundEffectManagerV1>,
    can_blur: bool,
    output_power: Option<ZwlrOutputPowerManagerV1>,
}

pub struct Options {
    pub pam_service: String,
    /// PAM service for the fingerprint (pam_fprintd), tried alongside.
    pub fingerprint_service: Option<String>,
    /// Still pictures to try, in order.
    pub stills: Vec<PathBuf>,
    /// Written once the session is locked (the `rustpaper lock` parent waits
    /// on it).
    pub notify: Option<OwnedFd>,
}

/// Locks the session and returns once it is unlocked. Err when it could not
/// lock (another lock screen holds the session, no ext-session-lock).
pub fn run(adapter: &dyn LockAdapter, mut opts: Options) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland display: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let lacks = |what: &str| format!("the compositor lacks {what}");
    let mut st = State {
        compositor: globals
            .bind(&qh, 4..=6, ())
            .map_err(|_| lacks("wl_compositor"))?,
        subcompositor: globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| lacks("wl_subcompositor"))?,
        shm: globals.bind(&qh, 1..=1, ()).map_err(|_| lacks("wl_shm"))?,
        viewporter: globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| lacks("wp_viewporter"))?,
        dmabuf: globals.bind(&qh, 3..=5, ()).ok(),
        lock_mgr: globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| lacks("ext-session-lock-v1 (a lock screen protocol)"))?,
        lock: None,
        locked: false,
        finished: false,
        outputs: Vec::new(),
        _seat: globals.bind(&qh, 1..=9, ()).ok(),
        keyboard: None,
        pointer: None,
        cursor_shape: globals.bind(&qh, 1..=1, ()).ok(),
        cursor_device: None,
        pointer_on: None,
        xkb_ctx: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        xkb: None,
        password: Secret::default(),
        status: Status::Idle,
        caps_lock: false,
        panel: Panel::new(adapter.theme()),
        panel_dirty: true,
        still: None,
        dim: None,
        feed: FeedClient::connect(),
        next_id: 1,
        submit: None,
        repeat: Repeat::default(),
        user: super::pam::current_user(),
        finger: None,
        power: power::available(),
        pointer_surface: None,
        pointer_panel: None,
        power_hover: None,
        power_armed: None,
        power_go: None,
        panel_on: None,
        background_effect: globals.bind(&qh, 1..=1, ()).ok(),
        can_blur: false,
        output_power: globals.bind(&qh, 1..=1, ()).ok(),
    };
    for g in globals.contents().clone_list() {
        if g.interface == WlOutput::interface().name {
            st.add_output(&qh, globals.registry(), g.name, g.version);
        }
    }
    // output names and modes
    queue.roundtrip(&mut st).map_err(|e| e.to_string())?;

    st.dim = st.solid_buffer(&qh, [0, 0, 0], DIM_ALPHA);
    st.still = opts
        .stills
        .iter()
        .find_map(|p| st.still_buffer(&qh, p))
        .or_else(|| {
            let bg = adapter.theme().background;
            st.solid_buffer(&qh, bg, 0xff).map(|buffer| Still {
                buffer,
                size: (1, 1),
            })
        });
    if st.feed.is_some() {
        eprintln!("lock: showing the live wallpaper");
    }
    if st.can_blur {
        eprintln!("lock: the compositor blurs the wallpaper behind the panel");
    }

    st.lock = Some(st.lock_mgr.lock(&qh, ()));
    for i in 0..st.outputs.len() {
        st.create_lock_surface(&qh, i);
    }

    // PAM off the UI thread; `wake` interrupts poll when it answers
    let (to_pam, pam_rx) = mpsc::channel::<Vec<u8>>();
    let (pam_tx, from_pam) = mpsc::channel::<Result<(), String>>();
    let (wake_r, wake_w) = pipe()?;
    let finger_wake = wake_w.try_clone().map_err(|e| e.to_string())?;
    let (finger_tx, from_finger) = mpsc::channel::<Finger>();
    let mut finger_service = opts.fingerprint_service.clone();
    // every display off (the fingerprint rests meanwhile)
    let screens_off = Arc::new(AtomicBool::new(false));
    let service = opts.pam_service.clone();
    std::thread::spawn(move || {
        for mut password in pam_rx {
            let r = super::pam::authenticate(&service, &password);
            password.fill(0);
            if pam_tx.send(r).is_err() {
                break;
            }
            // SAFETY: one byte into our own pipe.
            unsafe { libc::write(wake_w.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
        }
    });

    let mut feed_retry = Instant::now() + FEED_RETRY;
    let mut minute = Instant::now() + Duration::from_secs(ui::secs_to_next_minute());
    let fd = conn.backend().poll_fd().as_raw_fd();
    loop {
        queue.dispatch_pending(&mut st).map_err(|e| e.to_string())?;
        if st.finished {
            if st.locked {
                // the compositor ended the lock itself
                return Ok(());
            }
            return Err("the session is already locked by another program".into());
        }
        if st.locked
            && let Some(n) = opts.notify.take()
        {
            // SAFETY: one byte into the parent's pipe, then it is closed.
            unsafe { libc::write(n.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
            adapter.on_locked();
        }
        // the fingerprint once locked (never before: an early match would
        // have nothing to unlock)
        if st.locked
            && let Some(service) = finger_service.take()
        {
            st.finger = Some(FINGER_HINT.into());
            st.panel_dirty = true;
            let (tx, wake) = (finger_tx.clone(), finger_wake.try_clone().ok());
            let off = screens_off.clone();
            std::thread::spawn(move || fingerprint_loop(&service, &tx, wake, &off));
        }
        screens_off.store(st.screens_off(), Ordering::Relaxed);
        if let Some(action) = st.power_go.take() {
            eprintln!("lock: {action:?}");
            std::thread::spawn(move || {
                if let Err(e) = power::run(action) {
                    eprintln!("lock: {e}");
                }
            });
        }
        if st
            .power_armed
            .is_some_and(|(_, until)| Instant::now() >= until)
        {
            st.power_armed = None;
            st.panel_dirty = true;
        }
        if let Some(pw) = st.submit.take() {
            st.status = Status::Checking;
            st.panel_dirty = true;
            let _ = to_pam.send(pw);
        }
        if Instant::now() >= minute {
            minute = Instant::now() + Duration::from_secs(ui::secs_to_next_minute());
            st.panel_dirty = true;
        }
        if st.feed.is_none() && Instant::now() >= feed_retry {
            feed_retry = Instant::now() + FEED_RETRY;
            st.feed = FeedClient::connect();
        }
        if st.panel_dirty {
            st.panel_dirty = false;
            for i in 0..st.outputs.len() {
                st.draw_panel(&qh, i);
            }
        }
        queue.flush().map_err(|e| e.to_string())?;

        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let feed_fd = st.feed.as_ref().map_or(-1, FeedClient::fd);
        let mut pfds = [
            libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: feed_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_r.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        if let Some(key) = st.repeat.due(Instant::now()) {
            st.key(key);
        }
        let mut wake_at = minute.min(feed_retry);
        if let Some(r) = st.repeat.next() {
            wake_at = wake_at.min(r);
        }
        if let Some((_, until)) = st.power_armed {
            wake_at = wake_at.min(until);
        }
        let until = wake_at.saturating_duration_since(Instant::now());
        let timeout = until.as_millis().clamp(1, 60_000) as i32;
        // SAFETY: three valid pollfds (a negative fd is ignored).
        let n = unsafe { libc::poll(pfds.as_mut_ptr(), 3, timeout) };
        if n > 0 && pfds[0].revents != 0 {
            if let Err(e) = guard.read() {
                use wayland_client::backend::WaylandError;
                let harmless = matches!(&e, WaylandError::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted));
                if !harmless {
                    return Err(format!("Wayland connection lost: {e}"));
                }
            }
        } else {
            drop(guard);
        }
        if n > 0 && pfds[1].revents != 0 {
            st.read_feed(&qh);
        }
        if n > 0 && pfds[2].revents != 0 {
            let mut b = [0u8; 16];
            // SAFETY: reading into our own buffer from our own pipe.
            unsafe { libc::read(wake_r.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
            while let Ok(r) = from_pam.try_recv() {
                match r {
                    Ok(()) => {
                        eprintln!("lock: unlocked");
                        st.unlock(&qh);
                        let _ = queue.roundtrip(&mut st);
                        return Ok(());
                    }
                    Err(msg) => {
                        eprintln!("lock: authentication failed: {msg}");
                        st.status = Status::Failed(friendly(&msg));
                        st.panel_dirty = true;
                    }
                }
            }
            while let Ok(f) = from_finger.try_recv() {
                match f {
                    Finger::Matched => {
                        eprintln!("lock: unlocked (fingerprint)");
                        st.unlock(&qh);
                        let _ = queue.roundtrip(&mut st);
                        return Ok(());
                    }
                    Finger::Message(m) => st.finger = Some(m),
                    Finger::GaveUp | Finger::Resting => st.finger = None,
                }
                st.panel_dirty = true;
            }
        }
    }
}

/// The fingerprint thread: pam_fprintd attempts, one after another, until a
/// finger matches. Each attempt is a `rustpaper lock --fingerprint` process
/// (mod.rs) whose messages go to the panel. Attempts that end at once
/// ([`FINGER_FAST`]) back off, and enough of them in a row end the loop (the
/// reader is gone).
///
/// The reader rests while it cannot be touched or seen: with the laptop's lid
/// closed (an external monitor in use, the reader under the lid; pam_fprintd
/// would wait out its timeout on every attempt, which is why Omarchy gates
/// its stacks with `omarchy-hw-laptop-closed`) and while every display is
/// off (`screens_off`, the displays' power from the compositor). A running
/// attempt is stopped then, and the next one starts once both are back.
fn fingerprint_loop(
    service: &str,
    tx: &mpsc::Sender<Finger>,
    wake: Option<OwnedFd>,
    screens_off: &AtomicBool,
) {
    let send = |f: Finger| {
        let ok = tx.send(f).is_ok();
        if let Some(w) = &wake {
            // SAFETY: one byte into the lock's own pipe.
            unsafe { libc::write(w.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
        }
        ok
    };
    let lid = Lid::new();
    let rest = || {
        if screens_off.load(Ordering::Relaxed) {
            Some("the displays are off")
        } else if lid.closed() {
            Some("the lid is closed")
        } else {
            None
        }
    };
    let mut fast: u32 = 0;
    let mut resting = false;
    loop {
        if let Some(why) = rest() {
            if !resting {
                resting = true;
                eprintln!("lock: fingerprint paused: {why}");
                if !send(Finger::Resting) {
                    return;
                }
            }
            std::thread::sleep(FINGER_REST_CHECK);
            continue;
        }
        if resting {
            resting = false;
            eprintln!("lock: fingerprint resumed");
            send(Finger::Message(FINGER_HINT.into()));
        }
        let started = Instant::now();
        match fingerprint_attempt(service, &send, &rest) {
            Attempt::Matched => {
                send(Finger::Matched);
                return;
            }
            // not the reader's fault: no backoff
            Attempt::Stopped => continue,
            Attempt::Failed => {}
        }
        if started.elapsed() < FINGER_FAST {
            fast += 1;
        } else {
            fast = 0;
        }
        if fast >= FINGER_GIVE_UP {
            eprintln!("lock: fingerprint reader unavailable; password only");
            send(Finger::GaveUp);
            return;
        }
        // a miss: the next attempt once its message ("Failed to match
        // fingerprint") could be read; the attempt's own prompt replaces it.
        // A fast failure: back off.
        std::thread::sleep(if fast > 0 {
            Duration::from_secs(2 * u64::from(fast))
        } else {
            FINGER_MISS_PAUSE
        });
    }
}

enum Attempt {
    Matched,
    Failed,
    /// Stopped by us (the reader rests).
    Stopped,
}

/// One fingerprint attempt in its own process; stopped (killed) as soon as
/// `rest` says the reader should rest.
fn fingerprint_attempt(
    service: &str,
    send: &dyn Fn(Finger) -> bool,
    rest: &dyn Fn() -> Option<&'static str>,
) -> Attempt {
    use std::io::BufRead;
    use std::os::unix::process::CommandExt;
    // /proc/self/exe: this very binary, even when an update replaced the file
    let mut cmd = std::process::Command::new("/proc/self/exe");
    cmd.args(["lock", "--fingerprint", service])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped());
    // SAFETY: only prctl between fork and exec: the attempt dies with the
    // lock (an unlock by password, a crash), which frees the reader.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("lock: fingerprint: {e}");
            return Attempt::Failed;
        }
    };
    let (line_tx, lines) = mpsc::channel::<String>();
    let reader = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if line_tx.send(line).is_err() {
                    break;
                }
            }
        })
    });
    let forward = || {
        while let Ok(m) = lines.try_recv() {
            send(Finger::Message(m));
        }
    };
    let outcome = loop {
        forward();
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break Attempt::Matched,
            Ok(Some(_)) | Err(_) => break Attempt::Failed,
            Ok(None) => {}
        }
        if rest().is_some() {
            let _ = child.kill();
            let _ = child.wait();
            break Attempt::Stopped;
        }
        std::thread::sleep(FINGER_POLL);
    };
    // its last messages (the reader thread ends at the pipe's EOF)
    if let Some(r) = reader {
        let _ = r.join();
    }
    if !matches!(outcome, Attempt::Stopped) {
        forward();
    }
    outcome
}

/// The laptop's lid, from logind (`LidClosed`; false without a lid). Debug
/// builds take `RUSTPAPER_LOCK_LID=<file>` instead, for nested tests: the lid
/// is closed while that file exists.
struct Lid {
    conn: Option<dbus::blocking::Connection>,
    /// The last answer and when it was asked (logind is asked at most every
    /// [`LID_CHECK`]).
    last: std::cell::Cell<(bool, Option<Instant>)>,
}

impl Lid {
    fn new() -> Self {
        Lid {
            conn: dbus::blocking::Connection::new_system().ok(),
            last: std::cell::Cell::new((false, None)),
        }
    }

    fn closed(&self) -> bool {
        if cfg!(debug_assertions)
            && let Some(file) = std::env::var_os("RUSTPAPER_LOCK_LID")
        {
            return std::path::Path::new(&file).exists();
        }
        let (closed, at) = self.last.get();
        if at.is_some_and(|t| t.elapsed() < LID_CHECK) {
            return closed;
        }
        use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
        let closed = self.conn.as_ref().is_some_and(|c| {
            c.with_proxy(
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                Duration::from_secs(2),
            )
            .get::<bool>("org.freedesktop.login1.Manager", "LidClosed")
            .unwrap_or(false)
        });
        self.last.set((closed, Some(Instant::now())));
        closed
    }
}

/// PAM's messages are terse ("Authentication failure"); the common case
/// reads better as the user would say it.
fn friendly(msg: &str) -> String {
    if msg.eq_ignore_ascii_case("Authentication failure") {
        "Wrong password".into()
    } else {
        msg.to_string()
    }
}

fn pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 into a 2-int array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err("pipe".into());
    }
    // SAFETY: fresh fds we own.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn memfd(len: usize) -> Option<OwnedFd> {
    // SAFETY: memfd_create with a static name; ftruncate on our own fd.
    unsafe {
        let fd = libc::memfd_create(c"rustpaper-lock".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return None;
        }
        let fd = OwnedFd::from_raw_fd(fd);
        (libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) == 0).then_some(fd)
    }
}

/// An shm buffer of `w`x`h` ARGB8888 filled by `fill` (B, G, R, A bytes).
fn shm_buffer(
    shm: &WlShm,
    qh: &QueueHandle<State>,
    (w, h): (u32, u32),
    kind: BufKind,
    fill: impl FnOnce(&mut [u8]),
) -> Option<WlBuffer> {
    let len = (w * h * 4) as usize;
    let fd = memfd(len)?;
    // SAFETY: mapping our own memfd of `len` bytes, unmapped below.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return None;
    }
    // SAFETY: the mapping is `len` bytes long.
    fill(unsafe { std::slice::from_raw_parts_mut(ptr.cast(), len) });
    // SAFETY: our mapping.
    unsafe { libc::munmap(ptr, len) };
    let pool: WlShmPool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        w as i32,
        h as i32,
        (w * 4) as i32,
        wl_shm::Format::Argb8888,
        qh,
        kind,
    );
    pool.destroy();
    Some(buffer)
}

impl State {
    fn add_output(
        &mut self,
        qh: &QueueHandle<Self>,
        registry: &WlRegistry,
        name: u32,
        version: u32,
    ) {
        let output: WlOutput = registry.bind(name, version.min(4), qh, name);
        self.outputs.push(Out {
            global: name,
            name: String::new(),
            mode: (0, 0),
            surface: None,
            lock_surface: None,
            viewport: None,
            dim: None,
            panel: None,
            size: (0, 0),
            configured: false,
            live: Vec::new(),
            showing_live: false,
            panel_at: None,
            blur: None,
            dpms: self
                .output_power
                .as_ref()
                .map(|m| m.get_output_power(&output, qh, name)),
            powered: true,
            output,
        });
    }

    /// Every display is off (the idle daemon's DPMS); false with none known.
    fn screens_off(&self) -> bool {
        !self.outputs.is_empty() && self.outputs.iter().all(|o| !o.powered)
    }

    /// The monitor that shows the panel: the chosen one while it exists,
    /// else the first.
    fn panel_output(&self) -> Option<u32> {
        self.panel_on
            .filter(|g| self.outputs.iter().any(|o| o.global == *g))
            .or_else(|| self.outputs.first().map(|o| o.global))
    }

    /// Moves the panel to the monitor showing `surface` (a lock surface or
    /// its dim layer).
    fn panel_to(&mut self, surface: &WlSurface) {
        let Some(o) = self.outputs.iter().find(|o| {
            o.surface.as_ref() == Some(surface)
                || o.dim.as_ref().is_some_and(|(s, _, _)| s == surface)
        }) else {
            return;
        };
        if self.panel_output() != Some(o.global) {
            self.panel_on = Some(o.global);
            self.panel_dirty = true;
        }
    }

    fn create_lock_surface(&mut self, qh: &QueueHandle<Self>, i: usize) {
        let Some(lock) = self.lock.clone() else {
            return;
        };
        let o = &mut self.outputs[i];
        if o.lock_surface.is_some() {
            return;
        }
        let surface = self.compositor.create_surface(qh, ());
        let lock_surface = lock.get_lock_surface(&surface, &o.output, qh, o.global);
        let viewport = self.viewporter.get_viewport(&surface, qh, ());
        // stacked in creation order: the dim layer, then the panel on top
        let sub = || {
            let s = self.compositor.create_surface(qh, ());
            // input goes to the lock surface itself
            let empty: WlRegion = self.compositor.create_region(qh, ());
            s.set_input_region(Some(&empty));
            empty.destroy();
            let sub = self.subcompositor.get_subsurface(&s, &surface, qh, ());
            let vp = self.viewporter.get_viewport(&s, qh, ());
            (s, sub, vp)
        };
        let dim = sub();
        let panel = sub();
        // the card behind the panel: the compositor blurs the wallpaper
        // under it (cheap there; a CPU blur of a live 4K frame is not)
        if self.can_blur
            && let Some(m) = &self.background_effect
        {
            let effect = m.get_background_effect(&panel.0, qh, ());
            let region: WlRegion = self.compositor.create_region(qh, ());
            for (x, y, w, h) in ui::card_region() {
                region.add(x, y, w, h);
            }
            effect.set_blur_region(Some(&region));
            region.destroy();
            o.blur = Some(effect);
        }
        o.surface = Some(surface);
        o.lock_surface = Some(lock_surface);
        o.viewport = Some(viewport);
        o.dim = Some(dim);
        o.panel = Some(panel);
    }

    fn solid_buffer(&self, qh: &QueueHandle<Self>, rgb: [u8; 3], alpha: u8) -> Option<WlBuffer> {
        let a = alpha as u32;
        let px = [
            (rgb[2] as u32 * a / 255) as u8,
            (rgb[1] as u32 * a / 255) as u8,
            (rgb[0] as u32 * a / 255) as u8,
            alpha,
        ];
        shm_buffer(&self.shm, qh, (1, 1), BufKind::Static, |d| {
            d.copy_from_slice(&px)
        })
    }

    fn still_buffer(&self, qh: &QueueHandle<Self>, path: &std::path::Path) -> Option<Still> {
        let img = image::open(path).ok()?;
        let img = if img.width() > STILL_MAX {
            img.resize(STILL_MAX, STILL_MAX, image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let rgba = img.to_rgba8();
        let size = (rgba.width(), rgba.height());
        let buffer = shm_buffer(&self.shm, qh, size, BufKind::Static, |d| {
            for (s, p) in rgba
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .zip(d.as_chunks_mut::<4>().0)
            {
                // opaque: the lock surface must cover the monitor
                p.copy_from_slice(&[s[2], s[1], s[0], 0xff]);
            }
        })?;
        eprintln!("lock: still picture {}", path.display());
        Some(Still { buffer, size })
    }

    /// The still picture on monitor `i`, cropped to cover it.
    fn show_still(&mut self, i: usize) {
        let o = &mut self.outputs[i];
        let (Some(still), Some(surface), Some(vp)) = (&self.still, &o.surface, &o.viewport) else {
            return;
        };
        let (iw, ih) = (still.size.0 as f64, still.size.1 as f64);
        let (ow, oh) = (o.size.0.max(1) as f64, o.size.1.max(1) as f64);
        // crop the image to the monitor's aspect ("cover")
        let (sw, sh) = if iw / ih > ow / oh {
            (ih * ow / oh, ih)
        } else {
            (iw, iw * oh / ow)
        };
        vp.set_source((iw - sw) / 2.0, (ih - sh) / 2.0, sw, sh);
        vp.set_destination(o.size.0 as i32, o.size.1 as i32);
        surface.attach(Some(&still.buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        o.showing_live = false;
    }

    fn on_configure(&mut self, qh: &QueueHandle<Self>, i: usize, serial: u32, w: u32, h: u32) {
        let o = &mut self.outputs[i];
        if let Some(ls) = &o.lock_surface {
            ls.ack_configure(serial);
        }
        o.size = (w, h);
        o.configured = true;
        if let (Some((ds, _, dvp)), Some(dim)) = (&o.dim, &self.dim) {
            dvp.set_destination(w as i32, h as i32);
            ds.attach(Some(dim), 0, 0);
            ds.damage_buffer(0, 0, 1, 1);
            ds.commit();
        }
        if !o.showing_live {
            self.show_still(i);
        } else if let (Some(s), Some(vp)) = (&o.surface, &o.viewport) {
            vp.set_destination(w as i32, h as i32);
            s.commit();
        }
        self.draw_panel(qh, i);
    }

    fn draw_panel(&mut self, qh: &QueueHandle<Self>, i: usize) {
        let here = self.panel_output() == Some(self.outputs[i].global);
        let o = &self.outputs[i];
        if !o.configured || o.size.0 == 0 {
            return;
        }
        let Some((ps, sub, pvp)) = &o.panel else {
            return;
        };
        if !here {
            if o.panel_at.is_some() {
                ps.attach(None, 0, 0);
                ps.commit();
                if let Some(s) = &o.surface {
                    s.commit();
                }
                self.outputs[i].panel_at = None;
            }
            return;
        }
        // pixels per logical pixel (fractional scaling included)
        let scale = if o.mode.0 > 0 {
            o.mode.0 as f32 / o.size.0 as f32
        } else {
            1.0
        }
        .max(1.0);
        let (time, date) = ui::now_strings();
        let buttons: Vec<ui::Button> = self
            .power
            .iter()
            .enumerate()
            .map(|(b, a)| ui::Button {
                label: a.label(),
                hover: self.power_hover == Some(b),
                armed: self.power_armed.is_some_and(|(armed, _)| armed == b),
            })
            .collect();
        let state = PanelState {
            time: &time,
            date: &date,
            typed: self.password.chars(),
            status: &self.status,
            caps_lock: self.caps_lock,
            user: self.user.as_deref(),
            fingerprint: self.finger.as_deref(),
            buttons: &buttons,
            card: o.blur.is_some(),
        };
        let Some(pm) = self.panel.draw(&state, scale) else {
            return;
        };
        let size = (pm.width(), pm.height());
        let Some(buffer) = shm_buffer(&self.shm, qh, size, BufKind::Panel, |d| {
            ui::rgba_to_argb(pm.data(), d)
        }) else {
            return;
        };
        let (lw, lh) = ui::PANEL;
        // centered, a little above the middle
        let x = (o.size.0 as i32 - lw as i32) / 2;
        let y = (o.size.1 as i32 - lh as i32) / 2 - (o.size.1 as i32 / 12);
        sub.set_position(x, y.max(0));
        pvp.set_destination(lw as i32, lh as i32);
        ps.attach(Some(&buffer), 0, 0);
        ps.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        ps.commit();
        // subsurfaces are synchronized: the parent's commit applies them
        if let Some(s) = &o.surface {
            s.commit();
        }
        self.outputs[i].panel_at = Some((x, y.max(0)));
    }

    fn read_feed(&mut self, qh: &QueueHandle<Self>) {
        let Some(feed) = &self.feed else { return };
        match feed.read() {
            Ok(events) => {
                for e in events {
                    match e {
                        FeedEvent::Frame(f) => self.show_frame(qh, f),
                        FeedEvent::Gone(key) => self.forget(key),
                    }
                }
            }
            Err(()) => {
                eprintln!("lock: the engine went away; keeping its last frame");
                self.feed = None;
                // a new engine's keys mean new buffers
                let keys: Vec<u64> = self
                    .outputs
                    .iter()
                    .flat_map(|o| o.live.iter().map(|b| b.key))
                    .collect();
                for k in keys {
                    self.forget(k);
                }
            }
        }
    }

    fn show_frame(&mut self, qh: &QueueHandle<Self>, f: FeedFrame) {
        let release = |st: &Self, key| {
            if let Some(feed) = &st.feed {
                feed.release(&f.output, key);
            }
        };
        let Some(i) = self
            .outputs
            .iter()
            .position(|o| o.name == f.output && o.configured)
        else {
            return release(self, f.key);
        };
        let cached = self.outputs[i]
            .live
            .iter()
            .find(|b| b.key == f.key && !b.gone)
            .map(|b| b.id);
        let id = match cached {
            Some(id) => id,
            None => {
                let (Some(dmabuf), false) = (&self.dmabuf, f.fds.is_empty()) else {
                    return release(self, f.key);
                };
                let params = dmabuf.create_params(qh, ());
                for (n, (fd, (offset, stride))) in f.fds.iter().zip(&f.planes).enumerate() {
                    params.add(
                        fd.as_fd(),
                        n as u32,
                        *offset,
                        *stride,
                        (f.modifier >> 32) as u32,
                        f.modifier as u32,
                    );
                }
                let id = self.next_id;
                self.next_id += 1;
                let buffer = params.create_immed(
                    f.size.0 as i32,
                    f.size.1 as i32,
                    f.fourcc,
                    zwp_linux_buffer_params_v1::Flags::empty(),
                    qh,
                    BufKind::Live(id),
                );
                params.destroy();
                self.outputs[i].live.push(LiveBuf {
                    id,
                    key: f.key,
                    buffer,
                    on_screen: false,
                    gone: false,
                });
                id
            }
        };
        let o = &mut self.outputs[i];
        let (Some(surface), Some(vp)) = (&o.surface, &o.viewport) else {
            return;
        };
        let Some(b) = o.live.iter_mut().find(|b| b.id == id) else {
            return;
        };
        vp.set_source(-1.0, -1.0, -1.0, -1.0);
        vp.set_destination(o.size.0 as i32, o.size.1 as i32);
        surface.attach(Some(&b.buffer), 0, 0);
        surface.damage_buffer(0, 0, f.size.0 as i32, f.size.1 as i32);
        surface.commit();
        b.on_screen = true;
        o.showing_live = true;
    }

    fn forget(&mut self, key: u64) {
        for o in &mut self.outputs {
            o.live.retain_mut(|b| {
                if b.key != key {
                    return true;
                }
                if b.on_screen {
                    b.gone = true;
                    return true;
                }
                b.buffer.destroy();
                false
            });
        }
    }

    fn released(&mut self, id: u64) {
        let mut done = None;
        for o in &mut self.outputs {
            if let Some(pos) = o.live.iter().position(|b| b.id == id) {
                let b = &mut o.live[pos];
                b.on_screen = false;
                done = Some((o.name.clone(), b.key, b.gone));
                if b.gone {
                    b.buffer.destroy();
                    o.live.remove(pos);
                }
            }
        }
        if let (Some((output, key, gone)), Some(feed)) = (done, &self.feed)
            && !gone
        {
            feed.release(&output, key);
        }
    }

    /// Whether holding `keycode` repeats it: what the keymap says, except
    /// Enter (a held Enter must not submit twice).
    fn repeats(&self, keycode: u32) -> bool {
        let Some(xkb) = &self.xkb else { return false };
        let code = xkb::Keycode::new(keycode + 8);
        let sym = xkb.key_get_one_sym(code).raw();
        xkb.get_keymap().key_repeats(code)
            && sym != xkb::keysyms::KEY_Return
            && sym != xkb::keysyms::KEY_KP_Enter
    }

    // xkbcommon names its keysym constants after X11 (KEY_Return)
    #[allow(non_upper_case_globals)]
    fn key(&mut self, keycode: u32) {
        let Some(xkb) = &self.xkb else { return };
        let code = xkb::Keycode::new(keycode + 8);
        let sym = xkb.key_get_one_sym(code).raw();
        let ctrl = xkb.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
        let text = xkb.key_get_utf8(code);
        if self.status == Status::Checking {
            return;
        }
        use xkb::keysyms::*;
        match sym {
            KEY_Return | KEY_KP_Enter => {
                if self.password.chars() > 0 {
                    self.submit = Some(self.password.take());
                }
            }
            KEY_BackSpace if ctrl => self.password.clear(),
            KEY_BackSpace => self.password.pop(),
            KEY_Escape => self.password.clear(),
            KEY_u if ctrl => self.password.clear(),
            _ if !ctrl && !text.is_empty() && !text.chars().any(char::is_control) => {
                self.password.push(&text);
            }
            _ => return,
        }
        if matches!(self.status, Status::Failed(_)) {
            self.status = Status::Idle;
        }
        self.panel_dirty = true;
    }

    fn unlock(&mut self, _qh: &QueueHandle<Self>) {
        for o in &mut self.outputs {
            if let Some(ls) = o.lock_surface.take() {
                ls.destroy();
            }
        }
        if let Some(lock) = self.lock.take() {
            lock.unlock_and_destroy();
        }
    }
}

// ---- Wayland events --------------------------------------------------------

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        st: &mut Self,
        reg: &WlRegistry,
        e: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match e {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                // a monitor plugged in while locked: its lock surface follows
                // once its name is known (wl_output.done)
                st.add_output(qh, reg, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(pos) = st.outputs.iter().position(|o| o.global == name) {
                    let o = st.outputs.remove(pos);
                    if let Some(p) = o.dpms {
                        p.destroy();
                    }
                    if let Some(b) = o.blur {
                        b.destroy();
                    }
                    st.panel_dirty = true;
                    if let Some(ls) = o.lock_surface {
                        ls.destroy();
                    }
                    if let Some(s) = o.surface {
                        s.destroy();
                    }
                    o.output.release();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        st: &mut Self,
        _: &WlOutput,
        e: wl_output::Event,
        global: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(i) = st.outputs.iter().position(|o| o.global == *global) else {
            return;
        };
        match e {
            wl_output::Event::Name { name } => st.outputs[i].name = name,
            wl_output::Event::Mode {
                flags: WEnum::Value(f),
                width,
                height,
                ..
            } if f.contains(wl_output::Mode::Current) => {
                st.outputs[i].mode = (width as u32, height as u32);
            }
            wl_output::Event::Done if st.lock.is_some() => st.create_lock_surface(qh, i),
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn event(
        st: &mut Self,
        _: &ExtSessionLockV1,
        e: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            ext_session_lock_v1::Event::Locked => {
                eprintln!("lock: session locked");
                st.locked = true;
            }
            ext_session_lock_v1::Event::Finished => st.finished = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, u32> for State {
    fn event(
        st: &mut Self,
        _: &ExtSessionLockSurfaceV1,
        e: ext_session_lock_surface_v1::Event,
        global: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = e
            && let Some(i) = st.outputs.iter().position(|o| o.global == *global)
        {
            st.on_configure(qh, i, serial, width, height);
        }
    }
}

impl Dispatch<WlBuffer, BufKind> for State {
    fn event(
        st: &mut Self,
        buffer: &WlBuffer,
        e: wl_buffer::Event,
        kind: &BufKind,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = e {
            match kind {
                BufKind::Live(id) => st.released(*id),
                BufKind::Panel => buffer.destroy(),
                BufKind::Static => {}
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        st: &mut Self,
        seat: &WlSeat,
        e: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = e
        else {
            return;
        };
        if caps.contains(wl_seat::Capability::Keyboard) && st.keyboard.is_none() {
            st.keyboard = Some(seat.get_keyboard(qh, ()));
        }
        if caps.contains(wl_seat::Capability::Pointer) && st.pointer.is_none() {
            let pointer = seat.get_pointer(qh, ());
            st.cursor_device = st
                .cursor_shape
                .as_ref()
                .map(|m| m.get_pointer(&pointer, qh, ()));
            st.pointer = Some(pointer);
        }
    }
}

impl State {
    /// The monitor whose wallpaper `surface` shows: the lock surface or the
    /// dim layer over it (both cover the monitor at 0,0). None for the panel.
    fn wallpaper_of(&self, surface: &WlSurface) -> Option<(String, (u32, u32))> {
        self.outputs
            .iter()
            .find(|o| {
                o.surface.as_ref() == Some(surface)
                    || o.dim.as_ref().is_some_and(|(s, _, _)| s == surface)
            })
            .map(|o| (o.name.clone(), o.size))
    }

    /// The pointer at (`x`, `y`) on `surface` (a lock surface or its dim
    /// layer: the subsurfaces take no input): panel coordinates when that
    /// is over the panel.
    fn over_panel(&self, surface: &WlSurface, x: f64, y: f64) -> Option<(f64, f64)> {
        let o = self.outputs.iter().find(|o| {
            o.surface.as_ref() == Some(surface)
                || o.dim.as_ref().is_some_and(|(s, _, _)| s == surface)
        })?;
        let (ax, ay) = o.panel_at?;
        let (px, py) = (x - f64::from(ax), y - f64::from(ay));
        let (w, h) = ui::PANEL;
        (px >= 0.0 && py >= 0.0 && px < f64::from(w) && py < f64::from(h)).then_some((px, py))
    }

    /// The pointer over a panel at (`x`, `y`): which power button it is on.
    fn hover_panel(&mut self, at: Option<(f64, f64)>) {
        self.pointer_panel = at;
        let hover = at.and_then(|(x, y)| ui::button_at(self.power.len(), x, y));
        if hover != self.power_hover {
            self.power_hover = hover;
            self.panel_dirty = true;
        }
    }

    /// A click on the panel: a power button arms, then acts on the second
    /// click while armed.
    fn click_panel(&mut self) {
        let Some(b) = self.power_hover else { return };
        match self.power_armed {
            Some((armed, until)) if armed == b && Instant::now() < until => {
                self.power_armed = None;
                self.power_go = self.power.get(b).copied();
            }
            _ => self.power_armed = Some((b, Instant::now() + ARM_FOR)),
        }
        self.panel_dirty = true;
    }

    fn send_pointer(&self, input: PointerInput) {
        if let (Some(feed), Some((name, _))) = (&self.feed, &self.pointer_on) {
            feed.pointer(name, input);
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        st: &mut Self,
        _: &WlPointer,
        e: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let motion = |on: &Option<(String, (u32, u32))>, x: f64, y: f64| {
            let (_, (w, h)) = on.as_ref()?;
            Some(PointerInput::Motion {
                x: x / f64::from((*w).max(1)),
                y: y / f64::from((*h).max(1)),
            })
        };
        match e {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                if let Some(d) = &st.cursor_device {
                    d.set_shape(serial, Shape::Default);
                }
                st.pointer_on = st.wallpaper_of(&surface);
                st.pointer_surface = Some(surface.clone());
                st.panel_to(&surface);
                let panel = st.over_panel(&surface, surface_x, surface_y);
                if std::env::var_os("RUSTPAPER_DEBUG_POINTER").is_some() {
                    eprintln!(
                        "lock: pointer enters at {surface_x:.0},{surface_y:.0} ({})",
                        if panel.is_some() {
                            "the panel"
                        } else {
                            "the wallpaper"
                        }
                    );
                }
                st.hover_panel(panel);
                if panel.is_none()
                    && let Some(m) = motion(&st.pointer_on, surface_x, surface_y)
                {
                    st.send_pointer(m);
                }
            }
            wl_pointer::Event::Leave { .. } => {
                st.send_pointer(PointerInput::Leave);
                st.pointer_on = None;
                st.pointer_surface = None;
                st.hover_panel(None);
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                let panel = st
                    .pointer_surface
                    .clone()
                    .and_then(|s| st.over_panel(&s, surface_x, surface_y));
                let was_on_panel = st.pointer_panel.is_some();
                st.hover_panel(panel);
                // over the panel the wallpaper gets nothing: it saw the
                // pointer leave
                if panel.is_some() {
                    if !was_on_panel {
                        st.send_pointer(PointerInput::Leave);
                    }
                } else if let Some(m) = motion(&st.pointer_on, surface_x, surface_y) {
                    st.send_pointer(m);
                }
            }
            wl_pointer::Event::Button { button, state, .. } => {
                let pressed = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
                if std::env::var_os("RUSTPAPER_DEBUG_POINTER").is_some() {
                    eprintln!(
                        "lock: button {button:#x} {} over {:?}",
                        if pressed { "pressed" } else { "released" },
                        st.pointer_panel
                    );
                }
                if st.pointer_panel.is_some() {
                    // BTN_LEFT
                    if pressed && button == 0x110 {
                        st.click_panel();
                    }
                    return;
                }
                st.send_pointer(PointerInput::Button { button, pressed });
            }
            wl_pointer::Event::Axis { axis, value, .. } => {
                st.send_pointer(PointerInput::Axis {
                    vertical: axis == WEnum::Value(wl_pointer::Axis::VerticalScroll),
                    value,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        st: &mut Self,
        _: &WlKeyboard,
        e: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                // SAFETY: the compositor's keymap fd and size, mapped read-only by xkbcommon.
                let keymap = unsafe {
                    xkb::Keymap::new_from_fd(
                        &st.xkb_ctx,
                        fd,
                        size as usize,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    )
                };
                if let Ok(Some(k)) = keymap {
                    st.xkb = Some(xkb::State::new(&k));
                }
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                st.key(key);
                if st.repeats(key) {
                    st.repeat.press(key, Instant::now());
                }
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Released),
                ..
            } => st.repeat.release(key),
            wl_keyboard::Event::RepeatInfo { rate, delay } => st.repeat.set(rate, delay),
            // the first focus places the panel (the compositor's focused
            // monitor); after that it follows the pointer
            wl_keyboard::Event::Enter { surface, .. } if st.panel_on.is_none() => {
                st.panel_to(&surface)
            }
            wl_keyboard::Event::Leave { .. } => st.repeat.held = None,
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(x) = &mut st.xkb {
                    x.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    let caps = x.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);
                    if caps != st.caps_lock {
                        st.caps_lock = caps;
                        st.panel_dirty = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwpLinuxDmabufV1,
        _: zwp_linux_dmabuf_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwpLinuxBufferParamsV1,
        e: zwp_linux_buffer_params_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_buffer_params_v1::Event::Failed = e {
            eprintln!("lock: the compositor refused a frame buffer");
        }
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for State {
    fn event(
        st: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        e: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities {
            flags: WEnum::Value(f),
        } = e
        {
            st.can_blur = f.contains(Capability::Blur);
        }
    }
}

impl Dispatch<ZwlrOutputPowerV1, u32> for State {
    fn event(
        st: &mut Self,
        power: &ZwlrOutputPowerV1,
        e: zwlr_output_power_v1::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = st.outputs.iter_mut().find(|o| o.global == *global) else {
            return;
        };
        match e {
            zwlr_output_power_v1::Event::Mode { mode } => {
                o.powered = mode != WEnum::Value(zwlr_output_power_v1::Mode::Off);
            }
            // another client controls it, or it went away: count it as on
            zwlr_output_power_v1::Event::Failed => {
                o.powered = true;
                power.destroy();
                o.dpms = None;
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: ignore ZwlrOutputPowerManagerV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_noop!(State: ignore WlSubcompositor);
delegate_noop!(State: ignore WlSubsurface);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlRegion);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WpViewporter);
delegate_noop!(State: ignore WpViewport);
delegate_noop!(State: ignore ExtSessionLockManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_edits_by_character_and_zeroes() {
        let mut s = Secret::default();
        s.push("ab");
        s.push("ç");
        assert_eq!(s.chars(), 3);
        s.pop();
        assert_eq!(s.0, b"ab");
        let taken = s.take();
        assert_eq!(taken, b"ab");
        assert_eq!(s.chars(), 0);
    }

    #[test]
    fn held_keys_repeat_after_the_delay_at_the_rate() {
        let t0 = Instant::now();
        let mut r = Repeat::default();
        r.set(20, 500);
        r.press(14, t0);
        assert_eq!(
            r.due(t0 + Duration::from_millis(499)),
            None,
            "not before the delay"
        );
        assert_eq!(r.due(t0 + Duration::from_millis(500)), Some(14));
        assert_eq!(
            r.next(),
            Some(t0 + Duration::from_millis(550)),
            "then every 1/20 s"
        );
        assert_eq!(r.due(t0 + Duration::from_millis(549)), None);
        assert_eq!(r.due(t0 + Duration::from_millis(550)), Some(14));
        r.release(30);
        assert!(r.next().is_some(), "another key's release changes nothing");
        r.release(14);
        assert_eq!(r.due(t0 + Duration::from_secs(5)), None);
        r.set(0, 500);
        r.press(14, t0);
        assert_eq!(r.next(), None, "rate 0: no repeat");
    }

    #[test]
    fn pam_failure_reads_naturally() {
        assert_eq!(friendly("Authentication failure"), "Wrong password");
        assert_eq!(friendly("Account locked"), "Account locked");
    }
}
