# Animated lock screen

The lock screen shows the live wallpaper (the same Wallpaper Engine render
as the desktop) behind a password prompt. It is Rustpaper's own lock
screen, so it works on any compositor with `ext-session-lock-v1`; what
depends on the desktop (how it authenticates, how it looks, which of its
lock triggers to route) lives in a lock adapter. Code: `crates/rustpaper-engine/src/lock/`.

## How it works

```
 rustpaper --service (engine)                 rustpaper lock --foreground
 ┌──────────────────────────────┐             ┌───────────────────────────────┐
 │ private stage: WE's dmabufs  │  frames     │ ext-session-lock-v1 surfaces  │
 │   ├─ mirror (layer surfaces) │ ──────────► │   wallpaper (WE's buffers)    │
 │   └─ feed server (feed.rs)   │ ◄────────── │   dim layer + panel (ui.rs)   │
 └──────────────────────────────┘  releases,  │ PAM on its own thread         │
     $XDG_RUNTIME_DIR/rustpaper/   pointer    └───────────────────────────────┘
       feed-<WAYLAND_DISPLAY>.sock                   ▲ started by
                                              rustpaper lock  ◄── keybinding, menu,
                                                    ▲             idle daemon
                                              rustpaper lock-daemon ◄── logind (suspend,
                                                                        lock-session), idle
```

- **`rustpaper lock`** (`lock/mod.rs`): starts the lock in the background
  (`lock --foreground`, in a new session so it outlives its caller) and
  returns once the session is locked, so it can run right before suspend.
  A second `rustpaper lock` while locked returns at once
  (`$XDG_RUNTIME_DIR/rustpaper/lock.lock`).
- **The lock** (`lock/screen.rs`): one lock surface per monitor (monitors
  plugged in while locked get one too) with three layers: the wallpaper,
  a dim layer (a 1x1 buffer scaled by `wp_viewport`, so the panel reads on
  any wallpaper) and the panel (`lock/ui.rs`: clock, date, password field
  with the user's name, status, the fingerprint's line, power buttons;
  drawn on the CPU with tiny-skia and ab_glyph into a small shm buffer,
  only when it changes).
- **One panel**: on the monitor the keyboard focus starts on (the
  compositor's focused monitor), then on the one the pointer last entered;
  the others show only the wallpaper.
- **Blur**: when the compositor offers `ext-background-effect-v1` with
  blur (Hyprland does), the panel gets a translucent rounded card and the
  compositor blurs the wallpaper under it (the blur region: the card as
  rectangles, its corners as strips). The compositor's GPU does it, on
  live frames too; without the protocol the panel stays as it was, on the
  dim layer only.
- **The frames** (`lock/feed.rs`): the engine sends the private stage's
  dmabufs (WE's own buffers) over a Unix seqpacket socket with
  `SCM_RIGHTS`; with a desktop stage, the mirror's capture buffers of WE's
  windows instead (GBM dmabufs, keys with the top bit set). A capture
  buffer the lock holds is not captured into again until the lock
  releases it. Each buffer's
  fds cross once per monitor; later frames of the same buffer carry only
  its key. Releases name the monitor: one WE buffer can show on several
  monitors (docs/ENGINE.md, "One render per wallpaper"). The
  lock imports them on the user's compositor like the mirror does: zero
  copy, no rendering of its own. The socket is per Wayland display and only
  accepts peers of the same uid.
- **Its own wallpaper:** the selector can give the lock screen a
  wallpaper of its own ("Apply to → Lock screen"). When the lock connects,
  the engine loads it into WE's windows and gives each monitor its desktop
  wallpaper back on unlock (docs/ENGINE.md, "What each monitor shows").
  WE needs 1-3 s to load it: until then the lock shows the desktop's.
- **Fallbacks:** with no engine (or no frame yet), the lock wallpaper's
  preview image, cropped to cover;
  then the adapter's picture (Omarchy: the theme background); then the
  theme's background color. If the engine goes away mid-lock, its last
  frame stays and the lock reconnects when an engine comes back.
- **The pointer:** over the wallpaper (the lock surface or the dim layer
  over it) the lock sends the pointer's position, as a fraction of the
  monitor, and its buttons and scrolls back over the same socket
  (`pointer` messages); the engine hands them to WE's window like the
  desktop's (docs/ENGINE.md, "Pointer"), so wallpapers that follow the
  cursor do here too. Over the panel nothing is sent (the subsurfaces take
  no input: the lock surface's coordinates are tested against the panel's
  place; entering it is a `leave` for the wallpaper). Only the pointer:
  the keyboard types the password and never leaves the lock. The cursor is
  the desktop's default (`cursor-shape-v1`). Verified on the real session
  (the user locked it): 十二时辰-SYKM 3496849678's sundial followed the
  mouse, and the 8 clicks reached `rustpaper-HDMI-A-1` (2026-11-23).
- **Keys:** held keys repeat at the compositor's rate and delay
  (`wl_keyboard.repeat_info`), Enter excepted; Ctrl+Backspace, Ctrl+U or
  Escape clear the field. Verified on a nested Sway: a held Backspace
  emptied a 20-character field, a short press deleted one.
- **Authentication** (`lock/pam.rs`): PAM with the adapter's service,
  every hidden prompt answered with the typed password; the password is
  zeroed after use. PAM runs on its own thread (it sleeps after a wrong
  password), so typing and drawing never block.
- **Fingerprint**: when the adapter has a fingerprint service
  (`fingerprint_service`: Omarchy's `omarchy-lock-fingerprint`, else the
  packaged `rustpaper-lock-fingerprint`, `auth required pam_fprintd.so`)
  and `fprintd-list` names an enrolled finger, a second thread runs that
  service once the session is locked, attempt after attempt, beside the
  password; either unlocks. Each attempt is a process of its own
  (`rustpaper lock --fingerprint <service>`, its messages as lines, exit 0
  on a match; it dies with the lock, `PR_SET_PDEATHSIG`): PAM cannot cancel
  a conversation from outside, and pam_fprintd waits on the reader up to
  its timeout. The reader rests while the laptop's lid is closed (logind's
  `LidClosed`: the reader is under the lid; Omarchy's stacks gate
  pam_fprintd with `omarchy-hw-laptop-closed` for the same reason) and
  while every display is off (`wlr-output-power-management`): the running
  attempt is stopped, fprintd frees the reader, the line goes away, and
  the next attempt starts once both are back. That conversation has no password to give: a
  stack that prompts for one fails, so the fingerprint never takes what the
  field is for. pam_fprintd's messages ("Place your finger...", "Failed to
  match fingerprint") show under the field. Attempts that end within 3 s
  never reached a finger (reader busy or gone): they back off, and five in
  a row end the fingerprint for this lock (the line disappears).
- **Power buttons** (`lock/power.rs`): Suspend, Restart, Shut down, those
  logind answers "yes" for (`CanSuspend`...; "challenge" would need a
  polkit dialog, which cannot show above the lock), and Switch user when
  the display manager offers it (LightDM and its forks: `SwitchToGreeter`
  on the seat in `XDG_SEAT_PATH`, when its `CanSwitch` says so; GDM's is
  private to GNOME Shell, and Omarchy logs in without one). The first
  click arms a button ("Shut down?", 4 s), the second acts. Four buttons
  narrow to fit the panel.
- **The daemon** (`lock/daemon.rs`, the `rustpaper-lock.service` user
  unit): holds a logind *delay* inhibitor for sleep and drops it only once
  `rustpaper lock` has returned (the session is locked) or 8 s passed;
  answers logind's `Lock` signal (`loginctl lock-session`); and, when the
  adapter asks, locks on idle through `ext-idle-notify-v1` (idle inhibitors,
  e.g. a playing video, are respected). `KillMode=process`: a lock started
  by the daemon survives a daemon restart.

### What the engine does while locked

- Frames go to the lock as long as it is connected. The engine tracks who
  holds each of WE's buffers (mirror, lock) and gives a buffer back to WE
  only when neither does. A plain counter is not enough: XWayland may
  commit the same buffer again before it was released, and the compositor
  releases it once.
- The mirror's layer surfaces, hidden under the lock, show a 1x1 black
  buffer instead (`Mirrors::set_locked`), so the compositor releases the WE
  buffer they held: WE renders into a few buffers only.
- The Playback rules do not pause WE while the lock shows the wallpaper
  (only the lock covers the monitors).

### Safety

- Only the wallpaper is shown: the frames come from WE's windows in the
  private stage, never from a capture of an output.
- The session unlocks only through `unlock_and_destroy` after PAM
  succeeded. If the lock process dies, the compositor keeps the session
  locked (Hyprland shows its "lock screen crashed" screen; recover from a
  TTY with `hyprctl --instance 0 'keyword misc:allow_session_lock_restore 1'`
  and `hyprctl --instance 0 dispatch exec rustpaper lock`).
- If another program already holds the session lock, `rustpaper lock`
  fails (exit 1) instead of fighting it.

## Lock adapters (`lock/adapter.rs`)

```rust
pub trait LockAdapter {
    fn name(&self) -> &'static str;
    fn pam_service(&self) -> String;
    fn theme(&self) -> Theme;                         // panel colors and font
    fn fallback_background(&self) -> Option<PathBuf>; // after the wallpaper's preview
    fn on_locked(&self);                              // what the desktop's own lock also did
    fn idle_lock_seconds(&self) -> Option<u32>;       // the daemon locks on idle
    fn enable(&self, exe: &Path) -> Result<Vec<String>, String>; // route the triggers
    fn disable(&self) -> Result<(), String>;          // give them back
    fn enabled(&self) -> bool;
}
```

`detect()` picks the adapter; `RUSTPAPER_LOCK_ADAPTER=omarchy|generic`
overrides it. A new desktop or distribution is one new adapter.

| Adapter | PAM service | Look | Triggers routed by `enable` |
|---|---|---|---|
| **Omarchy** (`omarchy.rs`) | `omarchy-lock-password` (Omarchy's own, with its faillock policy) | the theme's colors (`colors.toml`) and font (`omarchy-font-current`) | see below |
| **Generic** (`generic.rs`) | `rustpaper-lock` (installed by the packages: `auth include login`), else `login` | neutral dark | the daemon: lock before suspend and on `loginctl lock-session`. The keybinding and the idle daemon's lock command are the user's (`rustpaper lock`, or `loginctl lock-session`); `RUSTPAPER_LOCK_IDLE=<seconds>` in the daemon's environment makes it lock on idle itself |

### Omarchy

Omarchy's lock screen is a first-party plugin of its Quickshell shell, and
the shell grants the `authentication` capability only to first-party
plugins, so the live wallpaper cannot be added to Omarchy's lock from
outside. Every Omarchy lock trigger ends in `omarchy-shell lock lock`; the
adapter routes each one to `rustpaper lock` through Omarchy's own user
customization points, and `disable` reverts each:

| Trigger | Omarchy runs | Routed through |
|---|---|---|
| Super+Ctrl+L, lid closed | `omarchy-system-lock`, `omarchy-system-lid-close` | `o.rebind` in `~/.config/hypr/bindings.lua`, inside a block marked `-- rustpaper-lock-start` / `-- rustpaper-lock-end` (the lid command keeps Omarchy's logic: lock only without an external monitor, then reconcile the displays) |
| System menu > Lock | `omarchy-system-lock` | the `system.lock` id overridden in `~/.config/omarchy/extensions/omarchy-menu.jsonc` (marked block) |
| idle | the shell's idle service (`idle.lock` in `~/.config/omarchy/shell.json`) | the daemon takes the timeout over (kept in `~/.config/rustpaper/lock.json`) and sets `idle.lock` to 0; a timeout set later in Omarchy is taken over the same way |
| suspend | `omarchy-sleep-lock.service` | masked; the daemon locks before suspend |

After locking it does what `omarchy-system-lock` does: first keyboard
layout, lock 1Password, stop the screensaver.

## Using it

- Selector: **Animated lock screen** in the header (`rustpaper lock-setup
  enable|disable`).
- By hand: `rustpaper lock-setup enable|disable|status [--json]`;
  `rustpaper lock` locks now.
- The live wallpaper needs the engine running with the private stage (the
  default); otherwise the lock shows the still picture.

## Verified (2026-11-22, nested Sway 1.12 on a hidden output)

With a debug build, the generic adapter and a PAM config of our own
(`RUSTPAPER_LOCK_PAM_CONFDIR`, honored by debug builds only, with
`pam_deny` then `pam_permit`), the engine with `RUSTPAPER_NO_WE=1` and
`scripts/stage-test-window.py` standing in for WE:

- locked in 0.26 s; the lock showed the stage's frames live (the test
  window's colors kept changing behind the panel);
- typing showed one dot per character; a denied password showed "Wrong
  password" and kept the session locked; an accepted one unlocked, and the
  desktop's mirror took the frames back;
- `rustpaper lock` while locked returned 0 at once;
- engine stopped mid-lock: the last frame stayed; a new engine was picked
  up again and the frames resumed; with no frame yet, the wallpaper's
  preview showed;
- `rustpaper lock-daemon` took its sleep inhibitor (`systemd-inhibit
  --list`), found the session for `loginctl lock-session`, and locked after
  4 s idle (`RUSTPAPER_LOCK_IDLE=4`); killing the daemon left the lock
  running and released the inhibitor.

Not verified yet: the lock on a real session (only nested so far), suspend
(the `PrepareForSleep` path), the Omarchy adapter's `enable` on a real
Omarchy install (its file edits are unit-tested, `luac -p` checks the Lua),
real passwords through `omarchy-lock-password` and `rustpaper-lock`, the
cost of a 4K lock (no blur, so it should cost what the desktop mirror
costs).

## Verified (2026-11-29, nested Sway 1.12 on a hidden output)

Debug build, generic adapter, `RUSTPAPER_LOCK_PAM_CONFDIR` with stand-in
services; the engine with `--stage desktop`, `RUSTPAPER_NO_WE=1` and the
test window on the nested Sway's XWayland:

- the lock showed the desktop stage's captures live (the test window's
  colors changing behind the panel), and the desktop's mirror went on
  after each unlock;
- fingerprint with `pam_deny`: five quick failures, then the hint went
  away and the password unlocked; with `pam_echo` + `pam_permit` (and the
  password denied) the lock opened on the fingerprint as soon as it was
  locked;
- power buttons (`RUSTPAPER_LOCK_POWER=suspend,reboot,poweroff`, debug
  builds only: logged, never sent to logind): clicking Suspend through
  `swaymsg seat seat0 cursor` showed "Suspend?", a second click ran it;
  `RUSTPAPER_DEBUG_POINTER=1` logs the lock's pointer too.

## Verified (2026-11-29, nested Sway 1.12 and nested Hyprland 0.56.2)

Debug build on a hidden output, generic adapter, stand-in PAM services; the
fingerprint's service `pam_echo` + `pam_exec sleep 20` + `pam_deny` (an
attempt that waits like a reader):

- two nested outputs: the panel on the first, then on the second once the
  pointer entered it; four buttons (`RUSTPAPER_LOCK_POWER=switchtogreeter,
  ...`) fit, Switch user armed and acted on the second click (logged);
- every display off (`swaymsg output * power off`): "fingerprint paused:
  the displays are off", its process gone. Turning a nested output back on
  hangs the nested Sway itself (also without the lock), so the resume was
  checked with the lid instead: `RUSTPAPER_LOCK_LID=<file>` (debug builds:
  the lid is closed while the file exists) stopped the attempt and hid the
  line, removing the file started a new attempt and the line came back;
- unlocking by password left no fingerprint process behind;
- nested Hyprland: "the compositor blurs the wallpaper behind the panel",
  the card drawn, the wallpaper's pixel texture smooth inside it and sharp
  outside.

## Verified (2026-11-30, the real pam_fprintd and fprintd, virtual reader)

Without root: Arch's fprintd 1.94.5 and libfprint 1.94.100 extracted into a
scratch folder, fprintd on a private system bus (`dbus-daemon`,
`DBUS_SYSTEM_BUS_ADDRESS`, which pam_fprintd's sd-bus follows) with a
stand-in polkit authority on that bus only, libfprint's virtual device
(`FP_VIRTUAL_DEVICE=<socket>`, `SCAN <finger>` commands), a finger
enrolled with `fprintd-enroll`; the lock on a nested Sway with the service
`auth required <folder>/pam_fprintd.so` and the password denied:

- `fprintd-list` found the enrolled finger, so the lock turned the
  fingerprint on without `RUSTPAPER_LOCK_FINGERPRINT`;
- pam_fprintd's own prompt showed ("Swipe your right index finger across
  the fingerprint reader"); a wrong finger did not unlock (pam_fprintd
  asked again), the enrolled one unlocked ("unlocked (fingerprint)") and
  left no fingerprint process;
- with the lid "closed" mid-attempt the attempt's process was killed and
  fprintd let the reader go: after "resumed" the next attempt claimed it
  and the enrolled finger unlocked.

## Known gaps

- The fingerprint was verified with libfprint's virtual reader, not a
  physical one (this machine has none).
- No blur on compositors without `ext-background-effect-v1` (Sway): the
  dim layer only.
- Switch user only with LightDM-style display managers.
