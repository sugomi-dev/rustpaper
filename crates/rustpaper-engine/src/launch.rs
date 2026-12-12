//! `rustpaper we-launch %command%`: the Steam launch option for Wallpaper
//! Engine that lets the private stage host it.
//!
//! WE inherits Steam's environment, so it would open its windows on the
//! user's display. With this launch option Steam runs us first: when an
//! engine runs a private stage it has written the stage's X display to
//! `$XDG_RUNTIME_DIR/rustpaper/stage-display`. We then point WE at it
//! (`DISPLAY`) and drop `WAYLAND_DISPLAY`, so Proton uses X11 and not the
//! host's Wayland socket. Otherwise WE runs exactly as without us. Either
//! way we replace ourselves with the command Steam gave (`exec`).
//!
//! With `wine_wayland` on (state.json, `rustpaper we-proton enable`: WE's
//! compatibility tool is then GE-Proton) WE uses Wine's Wayland driver on
//! the stage's Wayland socket instead (`PROTON_ENABLE_WAYLAND=1`, no
//! `DISPLAY`), with no XWayland in between (docs/ENGINE.md).
//!
//! WE runs in a sandbox unless state.json's `sandbox` is off
//! ([`sandbox_env`]). Workshop code runs inside WE (SceneScript, `web`
//! wallpapers' Chromium), and Proton maps the container's root as `Z:`.
//! Steam's runtime container (pressure-vessel) shares the whole home by
//! default: measured in WE's mount namespace (2026-11-29), `/home` was
//! mounted as is, so a wallpaper could read `~/.ssh` or a browser profile
//! through `Z:\home\...`. `PRESSURE_VESSEL_SHARE_HOME=0` gives WE a
//! private home (`~/.var/app/com.steampowered.App431960`) instead; the
//! Steam library stays shared (pressure-vessel always shares Steam's
//! install), and we add what WE must reach: the Workshop folders (read
//! only) and Rustpaper's cache (`we::cache_dir`: the media DLL and its
//! files, the helper, the .bat files), and the wallpaper folders outside
//! the Workshop that the engine plays (`rustpaper <dir>`: [`share_folders`],
//! read only). `/tmp`, `/mnt`, `/media`, `/srv`
//! and `/opt` stay shared: pressure-vessel has no switch for them, and the
//! X sockets live in `/tmp`.
//!
//! With `offline` on too, WE also gets no network ([`cut_network`]): a
//! network namespace of its own with only loopback, entered through an
//! unprivileged user namespace that maps the user to itself. Everything WE
//! needs locally talks over path sockets, which namespaces do not separate:
//! X (`/tmp/.X11-unix`; libX11 tries the abstract socket first and falls back
//! to the path), Wayland, PipeWire, wineserver, and Steam's IPC with the game
//! (shared memory and sockets in `/tmp` and `/dev/shm`). pressure-vessel's
//! bwrap nests its own user namespace inside ours.
//!
//! Only audio-reactive mode uses Wine's PulseAudio driver ([`WeAudio`]).
//! The watchdog pauses WE with SIGSTOP (we::set_paused), and a stopped
//! winepulse client made pipewire-pulse 1.6.9 grow by the rate of its
//! stream (float32 2ch 48 kHz, 384 kB/s; measured ~440 kB/s) for as long as
//! WE stayed stopped: 37 GB in 4.6 days with a video wallpaper (WE paused
//! the whole time), returned only by restarting pipewire-pulse. Running,
//! the same stream stayed flat; through Wine's ALSA driver (which the Steam
//! runtime routes to pipewire-pulse too, "ALSA plug-in [wine64-preloader]")
//! it stayed flat stopped as well (90 s each, 2026-11-27). In audio-reactive
//! mode we keep WE running and shrink its paused windows instead.

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

/// Where an engine with a private stage publishes its X display (`:N`).
pub fn display_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("rustpaper/stage-display"))
}

/// Where an engine with a private stage publishes its Wayland socket name
/// (for Wine's Wayland driver).
pub fn wayland_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("rustpaper/stage-wayland"))
}

/// The private stage's display, when one is up (its X socket exists).
pub fn active_display() -> Option<String> {
    let d = std::fs::read_to_string(display_file()?).ok()?;
    let d = d.trim().to_string();
    let n = d.strip_prefix(':')?.parse::<u32>().ok()?;
    std::path::Path::new(&format!("/tmp/.X11-unix/X{n}"))
        .exists()
        .then_some(d)
}

/// WE's Steam launch option runs us (in any of the Steam accounts).
pub fn configured() -> bool {
    rustpaper_core::steam::local_configs().iter().any(|f| {
        rustpaper_core::steam::read_launch_options(f, rustpaper_core::paths::WE_APP_ID)
            .is_some_and(|o| o.contains("we-launch"))
    })
}

/// `rustpaper setup-steam`: sets WE's launch option to run this binary
/// first. Steam rewrites its config on exit, so a running Steam is closed
/// (`steam -shutdown`), the option written (one-time backup of each
/// localconfig.vdf), and Steam started again.
pub fn setup_steam() -> Result<(), String> {
    use rustpaper_core::steam;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let option = format!("\"{}\" we-launch %command%", exe.display());
    let files = steam::local_configs();
    if files.is_empty() {
        return Err("no Steam account found (userdata/<id>/config/localconfig.vdf)".into());
    }
    let app = rustpaper_core::paths::WE_APP_ID;
    if files
        .iter()
        .all(|f| steam::read_launch_options(f, app).as_deref() == Some(option.as_str()))
    {
        println!("already set: {option}");
        return Ok(());
    }
    with_steam_closed(|| {
        for f in &files {
            steam::write_launch_options(f, app, &option)?;
            println!("{}: LaunchOptions = {option}", f.display());
        }
        Ok(())
    })
}

/// Runs `write` with Steam closed (it rewrites its config files on exit):
/// a running Steam is closed (`steam -shutdown`) and started again after.
pub fn with_steam_closed(write: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    use rustpaper_core::steam;
    let was_running = steam::steam_running();
    if was_running {
        println!("closing Steam to write its config...");
        let _ = Command::new("steam").arg("-shutdown").status();
        let t = std::time::Instant::now();
        while steam::steam_running() {
            if t.elapsed() > std::time::Duration::from_secs(90) {
                return Err("Steam did not close; close it and run this again".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    let result = write();
    if was_running {
        println!("starting Steam again");
        let _ = Command::new("steam")
            .arg("-silent")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    result
}

/// The stage's Wayland socket, when one is up.
pub fn active_wayland() -> Option<String> {
    let name = std::fs::read_to_string(wayland_file()?).ok()?;
    let name = name.trim().to_string();
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    (!name.is_empty() && !name.contains('/') && runtime.join(&name).exists()).then_some(name)
}

/// WE's environment on the private stage: (variables to set, to remove).
/// Nothing when no stage is up.
fn stage_env(
    display: Option<String>,
    wayland: Option<String>,
    wine_wayland: bool,
) -> (Vec<(&'static str, String)>, Vec<&'static str>) {
    match (wine_wayland, wayland, display) {
        (true, Some(socket), _) => (
            vec![
                ("WAYLAND_DISPLAY", socket),
                ("PROTON_ENABLE_WAYLAND", "1".into()),
                ("RUSTPAPER_STAGE", "1".into()),
            ],
            vec!["DISPLAY"],
        ),
        (_, _, Some(display)) => (
            vec![("DISPLAY", display), ("RUSTPAPER_STAGE", "1".into())],
            vec!["WAYLAND_DISPLAY"],
        ),
        _ => (Vec::new(), Vec::new()),
    }
}

/// WE's audio driver, chosen by the launch option through Wine's DLL
/// overrides (the module docs say why winepulse is opt-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeAudio {
    /// No driver: no stream at all (volume 0).
    Off,
    /// Wine's ALSA driver.
    Alsa,
    /// Wine's default, PulseAudio, needed for output loopback.
    Pulse,
}

/// `WINEDLLOVERRIDES` entries that leave Wine's ALSA driver as WE's.
const NO_PULSE: &str = "winepulse.drv=d";
/// `WINEDLLOVERRIDES` entries that leave WE without audio (Proton ships
/// winepulse and winealsa).
const NO_AUDIO: &str = "winepulse.drv=d;winealsa.drv=d";

impl WeAudio {
    pub fn wanted() -> Self {
        let state = rustpaper_core::state::load();
        Self::driver(state.volume, state.audio_reactive)
    }

    fn driver(volume: u8, reactive: bool) -> Self {
        if reactive {
            Self::Pulse
        } else if volume == 0 {
            Self::Off
        } else {
            Self::Alsa
        }
    }

    /// The driver of a WE started with `WINEDLLOVERRIDES` = `overrides`.
    pub fn of(overrides: Option<&str>) -> Self {
        match overrides {
            Some(o) if o.contains(NO_AUDIO) => Self::Off,
            Some(o) if o.contains(NO_PULSE) => Self::Alsa,
            _ => Self::Pulse,
        }
    }

    /// `WINEDLLOVERRIDES` for WE: `current` (the user's own overrides,
    /// kept) plus ours.
    fn overrides(self, current: Option<String>) -> Option<String> {
        let ours = match self {
            Self::Off => NO_AUDIO,
            Self::Alsa => NO_PULSE,
            Self::Pulse => return current,
        };
        Some(match current.filter(|c| !c.is_empty()) {
            Some(c) => format!("{c};{ours}"),
            None => ours.to_string(),
        })
    }
}

/// In the environment of a WE started in its sandbox (read back by
/// `we::sandboxed`).
pub const SANDBOX_MARK: &str = "RUSTPAPER_SANDBOX";

/// In the environment of a WE started without network: "1", or "failed"
/// when the namespaces could not be made (WE then runs with network; the
/// engine does not restart it again for that).
pub const OFFLINE_MARK: &str = "RUSTPAPER_OFFLINE";

/// Cuts this process (and what it execs) off the network: a user namespace
/// mapping the user to itself, a network namespace with loopback up. Must
/// run while single-threaded (unshare refuses a user namespace otherwise).
fn cut_network() -> Result<(), String> {
    // SAFETY: plain syscalls on our own process.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    // SAFETY: as above.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) } != 0 {
        return Err(format!("unshare: {}", std::io::Error::last_os_error()));
    }
    let write = |file: &str, text: String| {
        std::fs::write(format!("/proc/self/{file}"), text).map_err(|e| format!("{file}: {e}"))
    };
    // an unprivileged user namespace may map only its creator's ids, and
    // its gid_map only once setgroups is denied
    write("setgroups", "deny".into())?;
    write("uid_map", format!("{uid} {uid} 1"))?;
    write("gid_map", format!("{gid} {gid} 1"))?;
    loopback_up()
}

/// Brings the new network namespace's `lo` up (it starts down; Chromium
/// and Wine use loopback for some of their own plumbing).
fn loopback_up() -> Result<(), String> {
    // SAFETY: a socket only for the ioctls below, closed at the end.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(format!("socket: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: a zeroed ifreq holding "lo", read and written by the kernel.
    let r = unsafe {
        let mut ifr: libc::ifreq = std::mem::zeroed();
        for (d, s) in ifr.ifr_name.iter_mut().zip(b"lo\0") {
            *d = *s as libc::c_char;
        }
        let mut r = libc::ioctl(fd, libc::SIOCGIFFLAGS, &mut ifr);
        if r == 0 {
            ifr.ifr_ifru.ifru_flags |= libc::IFF_UP as libc::c_short;
            r = libc::ioctl(fd, libc::SIOCSIFFLAGS, &ifr);
        }
        libc::close(fd);
        r
    };
    if r != 0 {
        return Err(format!("lo: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

/// In that environment too: the folders [`share_folders`] added, joined
/// by ':' (the engine restarts WE when one it needs is missing).
pub const SHARED_MARK: &str = "RUSTPAPER_SANDBOX_SHARED";

/// `$XDG_RUNTIME_DIR/rustpaper/sandbox-share`: the folders the next WE's
/// sandbox shares beyond the Workshop, one per line.
fn shared_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("rustpaper/sandbox-share"))
}

/// The engine, before it starts WE: wallpaper folders outside the Workshop
/// that WE must read (absolute; the sandbox shares them read only).
pub fn share_folders(dirs: &[PathBuf]) {
    let Some(file) = shared_file() else { return };
    let text: String = dirs
        .iter()
        .map(|d| format!("{}\n", d.to_string_lossy()))
        .collect();
    if std::fs::read_to_string(&file).ok().as_deref() == Some(text.as_str()) {
        return;
    }
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(&file, text) {
        eprintln!("sandbox: {}: {e}", file.display());
    }
}

/// What [`share_folders`] wrote: absolute folders that exist.
fn shared_folders() -> Vec<PathBuf> {
    let text = shared_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    text.lines()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .collect()
}

/// The sandbox's environment (module docs): a private home, plus `rw` and
/// `ro` shared with WE, appended to the user's own lists (`current_rw`,
/// `current_ro`: `PRESSURE_VESSEL_FILESYSTEMS_*`, colon-separated). Paths
/// holding a `:` cannot go into those lists and are left out (logged).
fn sandbox_env(
    rw: &[PathBuf],
    ro: &[PathBuf],
    current_rw: Option<String>,
    current_ro: Option<String>,
) -> Vec<(&'static str, String)> {
    let join = |current: Option<String>, paths: &[PathBuf]| {
        let mut list: Vec<String> = current
            .into_iter()
            .flat_map(|c| c.split(':').map(str::to_string).collect::<Vec<_>>())
            .filter(|c| !c.is_empty())
            .collect();
        for p in paths {
            let p = p.to_string_lossy();
            if p.contains(':') {
                eprintln!("rustpaper we-launch: {p} has a ':', not shared with the sandbox");
            } else if !list.iter().any(|c| *c == p) {
                list.push(p.into_owned());
            }
        }
        list.join(":")
    };
    let mut env = vec![
        ("PRESSURE_VESSEL_SHARE_HOME", "0".to_string()),
        (SANDBOX_MARK, "1".to_string()),
    ];
    let rw = join(current_rw, rw);
    let ro = join(current_ro, ro);
    if !rw.is_empty() {
        env.push(("PRESSURE_VESSEL_FILESYSTEMS_RW", rw));
    }
    if !ro.is_empty() {
        env.push(("PRESSURE_VESSEL_FILESYSTEMS_RO", ro));
    }
    env
}

/// What the sandbox shares besides the Steam install: (read-write,
/// read-only). WE's install is read-write (WE writes its config.json there,
/// and `WE_DIR` may point outside the Steam library).
fn sandbox_paths(shared: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut rw = Vec::new();
    if let Some(cache) = crate::we::cache_dir() {
        // pressure-vessel skips paths that do not exist
        let _ = std::fs::create_dir_all(&cache);
        rw.push(cache);
    }
    rw.extend(rustpaper_core::paths::we_dir());
    let mut ro = rustpaper_core::paths::wallpaper_dirs();
    ro.extend(shared.iter().cloned());
    (rw, ro)
}

pub fn run(command: &[String]) -> ! {
    let Some((program, args)) = command.split_first() else {
        eprintln!(
            "usage: rustpaper we-launch <command...>   (Steam launch option: rustpaper we-launch %command%)"
        );
        std::process::exit(2);
    };
    let mut cmd = Command::new(program);
    cmd.args(args);
    let state = rustpaper_core::state::load();
    let wine_wayland = state.wine_wayland;
    let (set, remove) = stage_env(active_display(), active_wayland(), wine_wayland);
    if !set.is_empty() {
        eprintln!("rustpaper we-launch: Wallpaper Engine on the private stage ({set:?})");
    }
    for (k, v) in set {
        cmd.env(k, v);
    }
    for k in remove {
        cmd.env_remove(k);
    }
    if state.sandbox {
        let shared = shared_folders();
        let (rw, ro) = sandbox_paths(&shared);
        let mut env = sandbox_env(
            &rw,
            &ro,
            std::env::var("PRESSURE_VESSEL_FILESYSTEMS_RW").ok(),
            std::env::var("PRESSURE_VESSEL_FILESYSTEMS_RO").ok(),
        );
        if !shared.is_empty() {
            let list: Vec<_> = shared.iter().map(|p| p.to_string_lossy()).collect();
            env.push((SHARED_MARK, list.join(":")));
        }
        if state.offline {
            match cut_network() {
                Ok(()) => env.push((OFFLINE_MARK, "1".into())),
                Err(e) => {
                    eprintln!("rustpaper we-launch: could not cut the network: {e}");
                    env.push((OFFLINE_MARK, "failed".into()));
                }
            }
        }
        eprintln!("rustpaper we-launch: Wallpaper Engine in its sandbox ({env:?})");
        for (k, v) in env {
            cmd.env(k, v);
        }
    }
    // Proton appends its own overrides to ours
    let audio = WeAudio::driver(state.volume, state.audio_reactive);
    if audio == WeAudio::Pulse {
        // Scope capture to WE. Leave other apps and the default input alone.
        cmd.env("PULSE_SOURCE", "@DEFAULT_MONITOR@");
    }
    eprintln!("rustpaper we-launch: Wallpaper Engine's audio: {audio:?}");
    if let Some(o) = audio.overrides(std::env::var("WINEDLLOVERRIDES").ok()) {
        cmd.env("WINEDLLOVERRIDES", o);
    }
    let err = cmd.exec();
    eprintln!("rustpaper we-launch: {program}: {err}");
    std::process::exit(127);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn we_gets_the_stage_it_can_use() {
        let x11 = stage_env(Some(":1".into()), Some("rustpaper-stage-7".into()), false);
        assert!(x11.0.contains(&("DISPLAY", ":1".to_string())));
        assert_eq!(x11.1, vec!["WAYLAND_DISPLAY"]);
        let way = stage_env(Some(":1".into()), Some("rustpaper-stage-7".into()), true);
        assert!(
            way.0
                .contains(&("WAYLAND_DISPLAY", "rustpaper-stage-7".to_string()))
        );
        assert!(way.0.contains(&("PROTON_ENABLE_WAYLAND", "1".to_string())));
        assert_eq!(way.1, vec!["DISPLAY"]);
        // asked for Wayland but no socket (older engine): X11 as before
        let fallback = stage_env(Some(":1".into()), None, true);
        assert!(fallback.0.contains(&("DISPLAY", ":1".to_string())));
        assert!(
            stage_env(None, None, true).0.is_empty(),
            "no stage: untouched"
        );
    }

    #[test]
    fn sandbox_shares_what_we_needs() {
        let env = sandbox_env(
            &[PathBuf::from("/h/.cache/rustpaper")],
            &[PathBuf::from("/h/ws"), PathBuf::from("/h/a:b")],
            None,
            Some("/mnt/x:/h/ws".into()),
        );
        let get = |k| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("PRESSURE_VESSEL_SHARE_HOME"), Some("0"));
        assert_eq!(get(SANDBOX_MARK), Some("1"));
        assert_eq!(
            get("PRESSURE_VESSEL_FILESYSTEMS_RW"),
            Some("/h/.cache/rustpaper")
        );
        // the user's own list kept, no duplicate, no path with a ':'
        assert_eq!(get("PRESSURE_VESSEL_FILESYSTEMS_RO"), Some("/mnt/x:/h/ws"));
        let none = sandbox_env(&[], &[], None, Some(String::new()));
        assert!(
            none.iter()
                .all(|(k, _)| !k.starts_with("PRESSURE_VESSEL_FILESYSTEMS"))
        );
    }

    #[test]
    fn loopback_is_opt_in_and_independent_of_playback_volume() {
        assert_eq!(WeAudio::driver(0, false), WeAudio::Off);
        assert_eq!(WeAudio::driver(50, false), WeAudio::Alsa);
        for volume in [0, 50] {
            let driver = WeAudio::driver(volume, true);
            assert_eq!(driver, WeAudio::Pulse);
            assert_eq!(driver.overrides(Some("x=n".into())).as_deref(), Some("x=n"));
        }
    }

    #[test]
    fn audio_driver_overrides() {
        assert_eq!(WeAudio::Off.overrides(None).as_deref(), Some(NO_AUDIO));
        assert_eq!(
            WeAudio::Off.overrides(Some("d3d11=n".into())).as_deref(),
            Some("d3d11=n;winepulse.drv=d;winealsa.drv=d")
        );
        assert_eq!(
            WeAudio::Alsa.overrides(Some(String::new())).as_deref(),
            Some(NO_PULSE)
        );
        assert_eq!(
            WeAudio::Alsa.overrides(Some("d3d11=n".into())).as_deref(),
            Some("d3d11=n;winepulse.drv=d")
        );
        // read back from a running WE's environment (Proton appended its own)
        for a in [WeAudio::Off, WeAudio::Alsa] {
            let env = format!("{};nvapi=n", a.overrides(Some("x=n".into())).unwrap());
            assert_eq!(WeAudio::of(Some(&env)), a);
        }
        assert_eq!(WeAudio::of(Some("nvapi=n")), WeAudio::Pulse);
        assert_eq!(WeAudio::of(None), WeAudio::Pulse);
    }
}
