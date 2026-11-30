//! The lock panel's power buttons: suspend, reboot, power off, through
//! logind (`org.freedesktop.login1.Manager`), as a greeter offers them.
//!
//! Only what logind answers "yes" for is offered (`CanSuspend`...): an
//! active local session normally may, without asking. "challenge" would need
//! a polkit agent's password dialog, which cannot show above the lock, so
//! those stay hidden. Rebooting from the lock gives away nothing a power
//! button would not.

use std::time::Duration;

use dbus::blocking::Connection;

const LOGIN1: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Suspend,
    Reboot,
    PowerOff,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::Suspend, Action::Reboot, Action::PowerOff];

    pub fn label(self) -> &'static str {
        match self {
            Action::Suspend => "Suspend",
            Action::Reboot => "Restart",
            Action::PowerOff => "Shut down",
        }
    }

    /// logind's method (its `Can<method>` says whether we may).
    fn method(self) -> &'static str {
        match self {
            Action::Suspend => "Suspend",
            Action::Reboot => "Reboot",
            Action::PowerOff => "PowerOff",
        }
    }
}

/// What logind lets this session do without asking. Debug builds take
/// `RUSTPAPER_LOCK_POWER=suspend,reboot,poweroff` instead (nested tests, so
/// a click never reaches the real machine).
pub fn available() -> Vec<Action> {
    if cfg!(debug_assertions)
        && let Ok(list) = std::env::var("RUSTPAPER_LOCK_POWER")
    {
        return Action::ALL
            .into_iter()
            .filter(|a| list.split(',').any(|w| w.eq_ignore_ascii_case(a.method())))
            .collect();
    }
    let Ok(conn) = Connection::new_system() else {
        return Vec::new();
    };
    let manager = conn.with_proxy(LOGIN1, "/org/freedesktop/login1", TIMEOUT);
    Action::ALL
        .into_iter()
        .filter(|a| {
            let can: Result<(String,), _> =
                manager.method_call(MANAGER, format!("Can{}", a.method()), ());
            can.is_ok_and(|(answer,)| answer == "yes")
        })
        .collect()
}

/// Asks logind to do `action` (non-interactive). Debug builds with
/// `RUSTPAPER_LOCK_POWER` set only log it.
pub fn run(action: Action) -> Result<(), String> {
    if cfg!(debug_assertions) && std::env::var_os("RUSTPAPER_LOCK_POWER").is_some() {
        eprintln!("lock: power action {action:?} (test: not sent to logind)");
        return Ok(());
    }
    let conn = Connection::new_system().map_err(|e| e.to_string())?;
    let manager = conn.with_proxy(LOGIN1, "/org/freedesktop/login1", TIMEOUT);
    manager
        .method_call::<(), _, _, _>(MANAGER, action.method(), (false,))
        .map_err(|e| format!("{}: {e}", action.method()))
}
