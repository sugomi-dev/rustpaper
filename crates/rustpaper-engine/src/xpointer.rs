//! The pointer for WE's windows on a desktop stage: synthetic X events.
//!
//! On a desktop stage WE's windows sit on hidden outputs of the user's
//! compositor, where the user's pointer never goes, so cursor-following
//! wallpapers never moved (the private stage has a seat of its own for
//! that, stage.rs). Here the mirror's surfaces take the pointer as on the
//! private stage and the engine sends WE's window, on the X server WE uses
//! (the user's XWayland), the motion and button events itself
//! (`SendEvent`, to the client that created the window: Wine). The user's
//! own pointer and every other X client are untouched: nothing is warped
//! and nothing goes through XTest.
//!
//! Wine takes the events as input to that window and records the cursor
//! position with them. But Wine's `GetCursorPos` (what WE's renderers poll)
//! asks the X server for the real pointer again once its own position is
//! 100 ms old (win32u `NtUserGetCursorPos`), which would put the cursor
//! back wherever XWayland last saw the user's pointer. So while the pointer
//! is over a wallpaper the last position is sent again every
//! [`KEEP_ALIVE`], a pixel apart in turns (an unchanged position does not
//! count as a change for Wine).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ButtonPressEvent, ConnectionExt,
    EventMask, KeyButMask, MOTION_NOTIFY_EVENT, Motion, MotionNotifyEvent, Window,
};
use x11rb::rust_connection::RustConnection;

use crate::stage::PointerInput;

/// How often a resting pointer's position is sent again (under Wine's
/// 100 ms).
const KEEP_ALIVE: Duration = Duration::from_millis(50);

pub struct XPointer {
    conn: RustConnection,
    root: Window,
    net_wm_name: Atom,
    utf8: Atom,
    /// WE's windows by title.
    windows: HashMap<String, Window>,
    /// Where the pointer rests: (window, x, y within it), and when it was
    /// last sent.
    at: Option<(Window, i16, i16)>,
    sent: Instant,
    /// A pixel to the side on every other keep-alive.
    nudge: bool,
    /// The buttons held (X's state mask).
    buttons: u16,
}

impl XPointer {
    /// Connects to X `display` (WE's `DISPLAY`).
    pub fn connect(display: &str) -> Option<Self> {
        let (conn, screen) = x11rb::connect(Some(display))
            .map_err(|e| eprintln!("pointer: X display {display}: {e}"))
            .ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let atom = |name: &[u8]| Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom);
        let (net_wm_name, utf8) = (atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?);
        Some(XPointer {
            conn,
            root,
            net_wm_name,
            utf8,
            windows: HashMap::new(),
            at: None,
            sent: Instant::now(),
            nudge: false,
            buttons: 0,
        })
    }

    /// The top-level window titled `title` (Wine's windows are children of
    /// the root; XWayland's window managers do not reparent).
    fn window(&mut self, title: &str) -> Option<Window> {
        if let Some(w) = self.windows.get(title) {
            return Some(*w);
        }
        let tree = self.conn.query_tree(self.root).ok()?.reply().ok()?;
        let found = tree.children.into_iter().find(|&w| {
            let name = |prop: Atom, ty: Atom| {
                self.conn
                    .get_property(false, w, prop, ty, 0, 256)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| r.value)
            };
            name(self.net_wm_name, self.utf8)
                .filter(|v| !v.is_empty())
                .or_else(|| name(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()))
                .is_some_and(|v| v == title.as_bytes())
        })?;
        self.windows.insert(title.to_string(), found);
        Some(found)
    }

    /// `window`'s size and its origin on the root.
    fn geometry(&self, window: Window) -> Option<(u16, u16, i16, i16)> {
        let g = self.conn.get_geometry(window).ok()?.reply().ok()?;
        let t = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        Some((g.width, g.height, t.dst_x, t.dst_y))
    }

    /// The user's pointer input over the monitor whose WE window is
    /// titled `title`.
    pub fn send(&mut self, title: &str, input: PointerInput) {
        if matches!(input, PointerInput::Leave) {
            self.at = None;
            return;
        }
        let Some(window) = self.window(title) else {
            return;
        };
        if self.deliver(window, input).is_none() {
            // gone (WE restarted): looked up again next time
            self.windows.remove(title);
            self.at = None;
        }
    }

    fn deliver(&mut self, window: Window, input: PointerInput) -> Option<()> {
        match input {
            PointerInput::Motion { x, y } => {
                let (w, h, ..) = self.geometry(window)?;
                let px = (x * f64::from(w)).clamp(0.0, f64::from(w.max(1) - 1)) as i16;
                let py = (y * f64::from(h)).clamp(0.0, f64::from(h.max(1) - 1)) as i16;
                self.at = Some((window, px, py));
                self.motion(window, px, py)
            }
            PointerInput::Button { button, pressed } => {
                let (detail, mask) = x_button(button)?;
                self.button(window, detail, pressed)?;
                if pressed {
                    self.buttons |= mask;
                } else {
                    self.buttons &= !mask;
                }
                Some(())
            }
            PointerInput::Axis { vertical, value } => {
                // X scrolls are presses of buttons 4-7
                let detail = match (vertical, value < 0.0) {
                    (true, true) => 4,
                    (true, false) => 5,
                    (false, true) => 6,
                    (false, false) => 7,
                };
                self.button(window, detail, true)?;
                self.button(window, detail, false)
            }
            PointerInput::Leave => Some(()),
        }
    }

    /// Sends the resting pointer's position again when it is due (call
    /// often; it does nothing in between).
    pub fn keep_alive(&mut self) {
        let Some((window, x, y)) = self.at else {
            return;
        };
        if self.sent.elapsed() < KEEP_ALIVE {
            return;
        }
        self.nudge = !self.nudge;
        let x = if self.nudge { x.saturating_add(1) } else { x };
        if self.motion(window, x, y).is_none() {
            self.at = None;
        }
    }

    fn motion(&mut self, window: Window, x: i16, y: i16) -> Option<()> {
        let (.., ox, oy) = self.geometry(window)?;
        let event = MotionNotifyEvent {
            response_type: MOTION_NOTIFY_EVENT,
            detail: Motion::NORMAL,
            sequence: 0,
            time: x11rb::CURRENT_TIME,
            root: self.root,
            event: window,
            child: x11rb::NONE,
            root_x: ox.saturating_add(x),
            root_y: oy.saturating_add(y),
            event_x: x,
            event_y: y,
            state: KeyButMask::from(self.buttons),
            same_screen: true,
        };
        self.sent = Instant::now();
        // no event mask: delivered to the window's creator (Wine)
        self.conn
            .send_event(false, window, EventMask::NO_EVENT, event)
            .ok()?;
        self.conn.flush().ok()
    }

    fn button(&mut self, window: Window, detail: u8, pressed: bool) -> Option<()> {
        let (_, x, y) = self.at.filter(|a| a.0 == window)?;
        let (.., ox, oy) = self.geometry(window)?;
        let event = ButtonPressEvent {
            response_type: if pressed {
                BUTTON_PRESS_EVENT
            } else {
                BUTTON_RELEASE_EVENT
            },
            detail,
            sequence: 0,
            time: x11rb::CURRENT_TIME,
            root: self.root,
            event: window,
            child: x11rb::NONE,
            root_x: ox.saturating_add(x),
            root_y: oy.saturating_add(y),
            event_x: x,
            event_y: y,
            state: KeyButMask::from(self.buttons),
            same_screen: true,
        };
        self.conn
            .send_event(false, window, EventMask::NO_EVENT, event)
            .ok()?;
        self.conn.flush().ok()
    }
}

/// A Linux button code (`BTN_LEFT`...) as X's button and state mask bit.
fn x_button(code: u32) -> Option<(u8, u16)> {
    Some(match code {
        0x110 => (1, u16::from(KeyButMask::BUTTON1)),
        0x112 => (2, u16::from(KeyButMask::BUTTON2)),
        0x111 => (3, u16::from(KeyButMask::BUTTON3)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_buttons_map_to_x() {
        assert_eq!(x_button(0x110).map(|b| b.0), Some(1));
        assert_eq!(x_button(0x111).map(|b| b.0), Some(3));
        assert_eq!(x_button(0x112).map(|b| b.0), Some(2));
        assert_eq!(x_button(0x113), None, "side buttons are not sent");
    }
}
