# The engine: Wallpaper Engine under Proton, mirrored onto the desktop

`rustpaper <wallpaper dir>` (crate `rustpaper-engine`) does not render
wallpapers. The real Wallpaper Engine (WE) does, under Proton, and Rustpaper
puts its output on the Wayland desktop. Until 2026-11 Rustpaper had its own
OpenGL reimplementation of WE's renderer. It reached 70/73 scenes without
SceneScript and 93/123 overall against a fidelity harness, but every
wallpaper still differed somewhere and the long tail never ended, so it was
replaced by this (the old code is in git history before the migration
commit).

## Architecture: one core, a stage, desktop adapters

```
                         core (identical on every desktop)
 ┌────────────────────────────────────────────────────────────────────────┐
 │ we.rs      WE under Proton: start via Steam, -control, config.json,    │
 │            applyProperties, stop its whole launch                      │
 │ launch.rs  `we-launch %command%` (WE's Steam launch option), setup-steam│
 │ config.rs  CLI / state.json (--service, SIGHUP reload, --stage)        │
 │ main.rs    targets, reload, watchdog, Playback rules                   │
 │ video.rs   video wallpapers in mpv (hardware decoding), private stage  │
 │ mirror.rs  layer-shell surfaces on the user's compositor               │
 │ lock/      the animated lock screen; feed.rs hands it the frames       │
 └──────────────┬─────────────────────────────────────┬───────────────────┘
                │ trait Stage                         │ trait Desktop
   ┌────────────┴────────────────────┐   ┌────────────┴─────────────────────┐
   │ stage.rs: private stage         │   │ hyprland.rs  sway.rs  generic.rs │
   │ (our Smithay compositor +       │   │ monitors, what covers them;      │
   │  XWayland; WE's dmabufs go      │   │ Hyprland and Sway also offer a   │
   │  straight to the surfaces)      │   │ desktop stage (headless outputs) │
   └─────────────────────────────────┘   └──────────────────────────────────┘
```

The core never talks to a compositor. Everything desktop-specific sits
behind two traits (`desktop/mod.rs`):
- **`Desktop`**: the real monitors and their pixel sizes, and what covers
  each one (fullscreen, maximized or tiled, focused, asleep), for the
  Playback rules.
- **`Stage`**: a place where WE's windows live out of the user's sight but
  rendered. It must:
  - prepare it once per monitor;
  - keep WE's own UI hidden;
  - repair it every 2 s (`tend`).

  Normally this is the private stage (`stage.rs`). The Hyprland and Sway
  adapters also offer a **desktop stage** inside the user's compositor, the
  original design. Compositors only render (and so only let us capture)
  windows they consider visible, so a desktop stage needs headless outputs
  and rules.

Supporting a desktop = a `Desktop` adapter. `desktop::detect()` picks
Hyprland (`HYPRLAND_INSTANCE_SIGNATURE`), Sway (`SWAYSOCK`), or else the
generic adapter. The generic adapter reads the monitors from the
compositor's `wl_output`s and works with the private stage on any
compositor with layer-shell; it cannot tell what covers a monitor, so the
Playback rules never pause there.

| Desktop | Adapter | Stage | Status |
|---|---|---|---|
| any with layer-shell | the private stage (below) hosts WE; the adapter only reports monitors and coverage | private | verified on Hyprland (with WE, 4K + 1080p at 60 fps) and on a nested Sway 1.12 (test X client) |
| Hyprland 0.56+ | `desktop/hyprland.rs` | private, or headless outputs `RP-<output>` + window rules | both stages verified with WE |
| Sway 1.11+ | `desktop/sway.rs` | private, or `create_output` + `workspace ... output` + `for_window` | both stages verified on a nested Sway 1.12 with a test X client (class `steam_app_431960`); not yet with WE on a real Sway session |
| niri, KDE, others | `desktop/generic.rs` (monitors from `wl_output`, no coverage) | private only | verified on a nested niri 26.04 with the test window (frames on niri's background, 2026-11-22); KDE not tried |
| GNOME | none | none | no layer-shell: needs a Shell extension to show the wallpaper |

What the user's compositor must offer: `zwlr-layer-shell` (the wallpaper
surfaces) and `zwp_linux_dmabuf_v1` (to show WE's buffers without a copy;
shm works too, at a CPU cost). Desktop stages also need
`ext-image-copy-capture` + `ext-foreign-toplevel-list` to capture WE's
windows. The mirror uses only these standard protocols.

Testing a stage without WE: `RUSTPAPER_NO_WE=1` runs only the stage and the
mirror, and `scripts/stage-test-window.py` (an X window titled
`rustpaper-<output>` with WE's window class) stands in for WE. Other
compositors were tested nested on a hidden headless output of Hyprland
(Sway with `WLR_BACKENDS=wayland`, niri); the nested compositor's window
must be on a *visible* workspace, or it gets no frames (Sway's measured
rate dropped to 0.1 fps until it was moved).

### The private stage (`stage.rs`)

The desktop stages borrow the user's compositor: headless outputs, rules,
and constant repairs. The private stage is Rustpaper's own instead:
- **What it is.** A headless Smithay compositor on its own thread, with its
  own XWayland. WE opens its windows there.
- **Monitors.** Each monitor is a `wl_output` of ours, so WE sees the real
  monitors.
- **Windows.** The X11 window manager gives `rustpaper-<output>` its
  monitor's exact geometry. WE's other windows (UI, dialogs) are mapped
  and shown nowhere. Nothing needs hiding, rules or repairs: Hyprland sees
  no WE window at all.
- **Buffers.** Each commit of a wallpaper window hands its dmabuf to the
  main thread, which attaches it as-is to the monitor's layer-shell surface
  on the user's compositor: no capture, no copy. The client buffer goes
  back to WE once the user's compositor released it, and shm buffers are
  copied.
- **Formats.** Our XWayland is offered exactly the dmabuf layouts the
  user's compositor imports, read from its `zwp_linux_dmabuf_v1` default
  feedback (Hyprland's main device gave XWayland glamor).
- **Measured.** WE on the private stage drew 60.0 fps on both monitors (4K
  and 1080p), with no WE window in Hyprland (2026-11-22).
- **Wayland clients.** The stage also listens on a Wayland socket of its
  own, `rustpaper-stage-<pid>` (its name in
  `$XDG_RUNTIME_DIR/rustpaper/stage-wayland`), with xdg-shell,
  subsurfaces, viewporter and a seat without devices. An xdg_toplevel
  titled like a wallpaper window is told to go fullscreen at its monitor's
  size, and only a dmabuf covering at least 90% of the monitor is
  forwarded. mpv plays video wallpapers through it (below); Wine's Wayland
  driver can too (not wired to WE's launch).

Choosing it: `state.json` `stage` (`auto`, `desktop` or `private`; the
selector's Settings page), or `--stage`. `auto` picks the private stage
once WE's launch option is set up, or when the desktop adapter has no stage
of its own. The stage is set up at startup, so a reload that changes it
(or an `auto` engine on a desktop stage seeing the launch option appear,
after the selector's "Set up Steam") runs the engine again in the same
process, like an update (below).

**Pointing WE at our display.** WE inherits Steam's environment. Its Steam
launch option `"<rustpaper>" we-launch %command%` (`launch.rs`) runs us
first:
- with a private stage up (its display in
  `$XDG_RUNTIME_DIR/rustpaper/stage-display`), we set `DISPLAY` to it,
  drop `WAYLAND_DISPLAY` and `exec` Steam's command;
- otherwise we change nothing. Verified: WE launched through the wrapper
  with no stage behaves as before.

`rustpaper setup-steam` writes that option into every account's
`localconfig.vdf` (`rustpaper_core::steam`, a KeyValues reader/writer whose
output reproduced the user's real file byte for byte). Steam keeps that
file in memory and rewrites it on exit, so the command closes Steam
(`steam -shutdown`), writes the option with a one-time backup, and starts
Steam again. When WE runs on another display at engine start, the engine
restarts it so Steam relaunches it onto the stage.

**Explicit sync** (`wp_linux_drm_syncobj_v1`, stage.rs). Offered when the
render node of the user's compositor's GPU can wait on syncobjs with an
eventfd (smithay's `supports_syncobj_eventfd`, Mutter's check; smithay's
`backend_drm` feature). A commit with an acquire point waits (a commit
blocker) until the GPU signalled it, so every buffer forwarded to the user's
compositor is finished; its release point is signalled when the user's
compositor released our use of it, or at once for a buffer shown nowhere.
A client may commit the same buffer again before that (it waits on release
points, not on `wl_buffer.release`): each commit's point is kept and all
are signalled on release. Losing one froze mpv's Vulkan swapchain for good
(its IPC stopped answering) a few switches into the first test.
`RUSTPAPER_NO_EXPLICIT_SYNC=1` turns it off. Verified (2026-11-29, RTX
4060 Ti, Wine's Wayland driver): Wine's Vulkan swapchain and mpv commit
with explicit sync ("a client commits with explicit sync"), both monitors
at 60 fps, clean frames through a dozen wallpaper and video switches.

**Pointer.** WE's wallpapers follow the cursor (parallax, eye tracking)
and take clicks. With the private stage the mirror's layer surfaces take
the pointer (their whole input region) and send its position, as a
fraction of the monitor, and its buttons and scrolls to the stage
(`PrivateStage::pointer`). The stage's `wl_seat` pointer delivers them to
the surface of WE's window on that monitor: XWayland turns them into the X
pointer WE reads, and Wine's Wayland driver reads them directly. A monitor
sharing another's window points into that window; one showing mpv's video
sends nothing to WE. The wallpaper gets the pointer only where no window
covers the desktop, as on Windows. The lock screen sends its pointer over
the frame feed and the engine forwards it the same way
(docs/LOCKSCREEN.md). Over it the cursor is the desktop's
default (`cursor-shape-v1`; a compositor without it keeps the old empty
input region, since the cursor would be undefined there). Verified on
Hyprland with the Wayland driver: 十二时辰-SYKM 3496849678's sundial
followed the mouse, and the clicks reached `rustpaper-HDMI-A-1`
(2026-11-23). `RUSTPAPER_DEBUG_POINTER=1` logs the stage's leaves and
buttons.

On a **desktop stage** (`xpointer.rs`) WE's windows sit on hidden outputs
of the user's compositor, where the user's pointer never goes. The mirror's
surfaces take the pointer there too, and the engine sends WE's window
synthetic X events (`SendEvent` to its creator, Wine, on WE's X server):
motion, buttons, scrolls as buttons 4-7. Nothing is warped and nothing goes
through XTest, so the user's pointer and other X clients are untouched.
Wine's `GetCursorPos` asks the X server for the real pointer again once its
own position is 100 ms old (win32u `NtUserGetCursorPos`), so the last
position is sent again every 50 ms, a pixel apart in turns, while the
pointer rests on a wallpaper. Verified on Hyprland (2026-11-29): the
sundial of 3496849678 on DP-1 turned to the cursor at the top-left, then to
the bottom-right, and stayed there 0.8 s later (past Wine's 100 ms).

**Clicks on web wallpapers** (`we_helper.rs`,
`crates/rustpaper-we-helper`). With the pointer forwarded, web wallpapers
hovered but ignored every click. WE draws them with an embedded Chromium
in child windows of its window (`WPEDesktopCEFWindow` >
`Chrome_WidgetWin_1` > `Chrome_RenderWidgetHostHWND`), and its
`webwallpaper64.exe` polls the cursor and the left button itself. It
forwards a click only when `WindowFromPoint` is the Windows desktop
(`SysListView32`, `SHELLDLL_DefView`, `Progman`) or carries the window
property `WallpaperEngineParent` = 1 (from its disassembly, WE of
2026-11-08). Wine has none of those windows, and WE does not set the
property on the windows of `-playInWindow`. So the engine keeps
`rustpaper-we-helper.exe` running inside WE's Proton prefix: a no_std
Windows program of 3 KB that, every 500 ms, sets that property on the
`rustpaper-*` windows and all their descendants (WE recreates the Chromium
windows with each wallpaper). It is started like the `-control` commands
(`we::spawn_in_we`), from a copy in `~/.cache/rustpaper` because WE's
container does not see `/usr/lib/rustpaper`. Killing the `start.exe` that
`wine` leaves as our child also ends it. It exits by itself 5 s after the
last `rustpaper-*` window is gone, so it never keeps WE's prefix alive
(Steam would refuse to start WE again). It costs ~0.1% of a core.
Verified on the periodic table 1828698678, Wayland driver: its filter
took clicks (2026-11-23).

**Media integration** (`media.rs`, `rustpaper_media.dll` in
`crates/rustpaper-we-helper`). Scenes can show what plays now (album
art, title, artist, playback state: SceneScript's `mediaThumbnailChanged`,
`mediaPropertiesChanged`, `mediaPlaybackChanged`...). WE gets it from its
helper `bin/winrtutil64.exe -parentprocess <WE> -messagehandler
__WPXProviderAPIMediaControlPID -mediainterface`, which reads Windows'
media sessions
(`Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager`,
"GSMTC"). Proton's Wine has no such class: traced with `WINEDEBUG=+relay`,
`RoGetActivationFactory` failed (`REGDB_E_CLASSNOTREG`, then
`CLASS_E_CLASSNOTAVAILABLE` from Wine's windows.media.dll), the helper
died on the unhandled C++/WinRT exception (c0000409), and a scene's album
art layer stayed visible with an empty, white texture (Frieren 3443507361,
2026-11-27). WE starts that helper once, when it starts, and never again
after it dies.

So the engine provides the class. `rustpaper_media.dll` (no_std, like the
helper .exe) implements the GSMTC classes WE's helper uses (manager,
session, media properties, playback info and controls, timeline, the
album art stream; `gsmtc.rs`), fed by files in `~/.cache/rustpaper/media`
next to it (`format.rs`): `state` (what plays), `art-<n>.png`, and
`cmd-<n>` (play, pause, next... from WE). The engine (`media.rs`):

- copies the DLL to `~/.cache/rustpaper` and registers it in WE's prefix
  (`reg add HKLM\Software\Microsoft\WindowsRuntime\ActivatableClassId\<class>
  /v DllPath`, in WE's container, like Wine's own classes), once per WE
  process. The registration needs WE running, so the first one (a new
  install, or new classes: a marker in the media folder) restarts WE once:
  its helper already gave up, and C++/WinRT keeps a factory it got;
- follows the session bus's MPRIS players (`org.mpris.MediaPlayer2.*`,
  every 500 ms): the one playing (the same one while it plays, else the
  last to start), else a paused one. It writes `state` when something
  changes (not when the position merely moves on: WE extrapolates from
  the position and its time; a jump of more than 2 s is a seek), and the
  album art when its URL changes (`file://`, or `http(s)://` through
  `curl`; decoded and saved as PNG, at most 512 px);
- carries out `cmd-*` files on that player (`Play`, `Pause`, `PlayPause`,
  `Stop`, `Next`, `Previous`, `SetPosition`, and the `Rate`, `Shuffle`
  and `LoopStatus` properties).

The DLL reads `state` again when its write time or size changes (checked
every 250 ms) and fires the session's events (`MediaPropertiesChanged`,
`PlaybackInfoChanged`, `TimelinePropertiesChanged`; the manager's
`CurrentSessionChanged` when a player appears or goes). Asynchronous
operations complete at once. WE's helper reads the album art with
`DataReader(stream)`, and Wine's `DataReaderFactory::CreateDataReader` is
a stub (wintypes.dll, GE-Proton 11-13): the DLL is also registered for
`Windows.Storage.Streams.DataReader` and gives a reader over our stream,
handing every other stream, and `FromBuffer`, to Wine's factory.
Verified with an MPRIS test player on a headless output: album art, title
and artist appeared in the Frieren scene, a new title replaced the old one
live, and a `pause` from WE's side paused the player (2026-11-27).

Like on Windows, no player means no session. A scene's album art then
looks as its author made it: Frieren 3443507361 draws a white solid layer
(100x100) and only paints the cover over it with a `blend` effect that
`mediaThumbnailChanged` turns on and off (`hasThumbnail`), so it shows a
white square while nothing plays, on Windows too. Before this, its cover
never appeared at all. A `media\trace` file next to the DLL makes it log
every call into its classes to `media\log.txt` (what it lacks, it logs
anyway).

**Stopping WE cleanly** (`we::restart`). Killing only `wallpaper64.exe`
left Wine's helpers (`wineserver`, `winedevice.exe`, ...) and the embedded
Chromium's `CrGpuMain` alive in WE's Steam container. Steam then refused
every new launch: `WaitingPrevProcess` -> `AppError_16` in
`~/.local/share/Steam/logs/console_log.txt`, until those processes were
gone. The engine now stops every process carrying `SteamAppId=431960` or
WE's Wine prefix in its environment (SIGTERM, then SIGKILL after 10 s).

## Engine lifecycle (any stage)

For each real monitor there is ONE long-lived WE window, `rustpaper-<output>`,
asked for with `-control openWallpaper -playInWindow` (`we.rs`).

**Switching wallpapers never opens or closes windows.** `openWallpaper` with
an existing window name loads the new wallpaper into that window. A first
design opened a window per engine and closed it on exit, and WE degraded
within minutes:
- a close (`closeWallpaper -location` or the compositor's) took down another
  window showing the same wallpaper;
- later `closeWallpaper` did nothing at all;
- new windows came up black, or pixelated with a wrong clock, at ~3 fps.

**What each monitor shows** (`config.rs` `Config::choice`, `main.rs`
`retarget`). Each monitor has a wallpaper per mode, chosen in the selector
(docs/SELECTOR.md, "Where each wallpaper shows"):
- **Desktop**: its own, else the one for every monitor;
- **Screensaver**, while idle: its screensaver wallpaper, else the
  screensaver for all, else its desktop's. The mirror's layer surfaces are
  raised from Bottom to Overlay with all input (`Mirrors::set_screensaver`,
  `zwlr_layer_surface.set_layer`), so the wallpaper covers every window;
  the first key or click ends it and does not reach the window under it.
  Idle comes from `ext-idle-notify-v1` (idle inhibitors, e.g. a playing
  video, hold it off). Only "display asleep" pauses it;
- **Lock**, while the lock screen shows the frames (`lock/feed.rs`): the
  lock screen's wallpaper, else its desktop's.

The engine checks the mode every loop and loads into each window what it
should show, only where that changed: same-wallpaper monitors are never
reloaded. A switch takes WE 1-3 s to load, during which the window keeps
showing the previous wallpaper. Verified with WE (2026-11-22): DP-1 and
HDMI-A-1 showing different wallpapers; a lock client connecting loaded the
lock wallpaper into both windows, and leaving gave each its desktop one
back. The screensaver was verified on a nested Sway (raised over a
terminal after the timeout, lowered by a key, the key not delivered, focus
back on the terminal).

**One render per wallpaper** (private stage; `main.rs` `assign` and
`share_plan`). Monitors that show the same wallpaper (same project and
property values) at aspect ratios within 1% share one WE window: the
largest monitor's. Its frames go to every monitor of the group, each
mirror scaling them to its monitor (`wp_viewport`, on the user's
compositor's GPU), so WE renders the wallpaper once instead of once per
monitor (with two monitors, half the WE cost). Different aspect ratios keep
a window each: sharing would crop or stretch. Each WE buffer goes back to WE
once every surface showing it (one bit per monitor's mirror and per
monitor on the lock screen) released it. A window a monitor stops using is
not closed (closing degrades WE, above): WE renders it at 160x90 from then
on, and its frames are dropped (see "WE's leftover window renders small"). Verified on a nested Sway
with two outputs (2026-11-23): one test window shown on both, the lock
screen showing it on both, buffers flowing after an unlock.

**Wine's X11 or Wayland driver** (`proton.rs`, `launch.rs`). WE renders
into a child window (`WS_CHILD`) of its top-level window, and Wine's X11
driver always renders child windows offscreen (`needs_offscreen_rendering`
in winex11: `client_surface_update_offscreen ... offscreen 1` with
`WINEDEBUG=+x11drv`, on Proton Experimental and GE-Proton alike) and
composites them into the top-level. So every frame is copied three times
inside XWayland: DXVK's Present into the offscreen window (always `Copy`,
never `Flip`), Wine's copy into the visible window, XWayland's copy into the
buffer it hands the stage. No registry key or variable changes that.
Wine's Wayland driver (GE-Proton only; Steam's builds ship winex11 alone)
makes the window an xdg_toplevel of the stage and the Vulkan swapchain a
subsurface, whose dmabufs the stage forwards as they are. Measured on the
real session (4K + 1080p sharing one window, a copy of WE with the same
wallpaper, 2026-11-23): CPU 15.8% -> 5.4% of a core (XWayland 9.5% -> 0),
the card 37.8 W -> 33.3 W, the whole GPU 35.8% -> 35.0% (WE's own GPU time
rose from 0.9% to 7.9%: NVIDIA's Wayland Vulkan path copies too). Again
with the installed 0.7.0 and the user's own WE, both drivers in turn: CPU
17.1% -> 4.7% (XWayland 10.5% -> 0), the card 33.0 W -> 31.7 W, the whole
GPU 36.6% -> 38.2% (noise). The first start on GE-Proton takes about 2
minutes (Steam runs WE's install script and `wineboot` updates the prefix
to GE's Wine; the engine's start timeout fires once and it asks again);
later switches pause the wallpaper for 30 s to a minute. Hence an
opt-in (`rustpaper we-proton enable`, the selector's Settings page), off by default.
With it on, `we-launch` sets `WAYLAND_DISPLAY` to the stage's socket and
`PROTON_ENABLE_WAYLAND=1` and removes `DISPLAY`, and the engine checks
WE's `WAYLAND_DISPLAY` (not its `DISPLAY`) to know it runs on the stage;
changing the setting restarts WE.

**Service mode.** `rustpaper --service` (the systemd user service the
selector manages, docs/SELECTOR.md) shows what `~/.config/rustpaper/state.json`
says (`rustpaper_core::state`). It re-reads it on SIGHUP
(`systemctl --user reload rustpaper`) and applies the change in place:
- a new wallpaper or new property values load into the same windows
  (only the windows whose wallpaper changed);
- new quality settings restart WE (see below);
- a volume or mute change reaches WE's audio streams on the next tick;
  crossing volume 0 restarts WE only when output capture is off.

The process never restarts, so the desktop never shows the plain
background. With nothing chosen yet it exits 0, so the service does not
loop. `rustpaper <dir> [...]` still works for manual runs.

When an engine exits:
- with a desktop stage, the windows and headless outputs stay for the next
  engine; when it is the last `rustpaper` running it sends `-control stop`,
  so WE renders nothing while no wallpaper is shown;
- with the private stage, its XWayland goes with it and WE loses its
  display. The next engine starts a new stage and has Steam launch WE onto
  it (15-30 s).

The systemd service avoids both by reloading in place. Without systemd, the
selector starts the next engine before stopping the old one.

**Updates** (`upgrade.rs`). A package update replaces `/usr/bin/rustpaper`
under the running engine and lock daemon, which ran on the old binary until
restarted by hand or at the next login: 0.12.0's media integration seemed
not to work after `omarchy update` (2026-11-27). The file a process runs
then shows as `<path> (deleted)` in `/proc/self/exe`. Once a new file has
been at that path for 10 s (the rest of the update, `/usr/lib/rustpaper`,
lands meanwhile), the engine leaves its loop as on SIGTERM, cleaning up as
usual, and replaces itself with the new binary and the same arguments
(`exec`): the same PID, so systemd sees no restart; the desktop shows the
plain background while the new engine starts its stage and WE again, as
with `systemctl --user restart rustpaper`. The lock daemon does the same
between its D-Bus waits. Verified by replacing a running engine's binary
the way pacman does (written aside, renamed over): 10 s later it logged the
update and came back in the same process on the new file.

A **watchdog** runs every 2 s. It lets the stage repair itself (`tend`:
workspace and fullscreen state on desktop stages), and asks WE again for a
window that is missing after 40 s. After two
unanswered requests it restarts WE, which is also the cure for the degraded
state above. A degraded WE whose windows still exist is found by their rate
(`health.rs`): a window that played at 15 fps or more and then, never
paused and on the desktop the whole time, delivered under 4 fps for two
minutes in a row restarts WE (at most every 15 minutes; a wallpaper slow
from the start never counts). No false restart through the tests of
2026-11-29 (an hour of switches, pauses, both stages); a WE throttled from
outside (SIGSTOP 1.5 s, SIGCONT 30 ms in a loop) dropped from 60 to 1.7
fps, and two minutes later the watchdog restarted it, back at 60 fps. It also applies the **Playback rules** (state.json, the
selector's Performance tab).
- **Conditions**, per monitor (from the desktop adapter's `coverage`, and
  `power::on_battery`):
  - a fullscreen window;
  - a maximized or tiled window on the active workspace (Hyprland tiles by
    default, so the wallpaper only shows in the gaps);
  - the focused window on that monitor;
  - display off (DPMS);
  - running on battery (a Mains adapter offline).
- **Actions.** Each condition is Keep running or Pause. A paused monitor
  stops capturing (desktop stage) or drops the stage's frames (private
  stage); when every monitor is paused, the engine pauses WE (private
  stage: SIGSTOP on its renderers, SIGCONT when one resumes; see "WE only
  when needed").
- **Defaults:** pause under fullscreen windows and when the display sleeps,
  like WE.
- **While the lock screen shows the wallpaper** (`lock/feed.rs`, private
  stage) WE is never paused: only the lock covers the monitors. The
  mirror's hidden surfaces park on a 1x1 buffer, and each WE buffer goes
  back to WE once neither the mirror nor the lock holds it
  (docs/LOCKSCREEN.md).

## Video wallpapers in mpv (`video.rs`)

**The one exception to "fidelity comes from WE".** A video wallpaper
(project.json `"type": "video"`) is a looping video file, so any player
shows the same picture. WE under Proton decodes it on the CPU: Proton's
Media Foundation goes through GStreamer/FFmpeg in software, and NVDEC stays
at 0%. The same 1080p24 H.264 wallpaper (Gargantua 827148653) on an RTX
4060 Ti, 2026-11-23:

| player | CPU (one core) | video decoder |
|---|---|---|
| WE under Proton (Proton Experimental or GE-Proton) | 22.7% | 0% |
| `mpv --hwdec=no` | 14.3% | 0% |
| `mpv --hwdec=auto` | 1.9% | 3% (NVDEC) |
| Rustpaper's mpv on the private stage (`--vo=gpu`, Vulkan decoding) | 1.85% (+ 0.9% for the debug engine) | 3% |

Scenes and web wallpapers stay on WE.

**How it works.** With the private stage and mpv installed (and the
selector's "Play videos with" on mpv, the default: `state.json`
`video_player`, `mpv` or `we`), the engine plays every video wallpaper that
a monitor *renders* (the owner of a shared group, `share_plan`) in mpv:
- **The window.** mpv is a Wayland client of the stage (`WAYLAND_DISPLAY`
  = the stage's socket, `DISPLAY` removed). Its window is titled
  `rustpaper-mpv-<output>`, never WE's `rustpaper-<output>`; the stage
  makes it fullscreen at the monitor's size and forwards its dmabufs like
  WE's, to the mirror and the lock screen.
- **One feed per monitor.** The engine tells the stage which window each
  monitor shows (`PrivateStage::set_feed`: WE's or mpv's); the other one's
  buffers go straight back to it. WE's long-lived window of a monitor that
  now plays a video is not closed (closing degrades WE), and without this
  its frames and mpv's would alternate on screen. Verified with a stand-in
  WE window on the same monitor: only mpv's frames shown, and switching to
  a scene showed the stand-in again at once.
- **Options.** `--no-config` (the user's mpv.conf, scripts and shaders stay
  out), `--vo=gpu`, `--hwdec=auto-safe`, `--loop-file=inf`, no OSC, OSD,
  input or cursor, `--panscan=1.0` with `--keepaspect-window=no` (cover:
  fill the monitor, crop the overflow), `--mute` and `--volume` from
  state.json (mpv takes the real volume, WE only mute), an
  `--input-ipc-server` socket in `$XDG_RUNTIME_DIR/rustpaper/`.
- **Over IPC:** another video loads with `loadfile` into the same window;
  mute and volume change in place; the Playback rules send `pause`.
- **Watchdog.** An mpv that exits is started again (at most every 10 s).
  mpv dies with the engine (`PR_SET_PDEATHSIG`; SIGKILL, because after its
  compositor vanished mpv hung on SIGTERM).
- **WE only when needed.** WE is started only when some monitor shows, in
  any mode (desktop, lock, screensaver when enabled), a wallpaper that is
  not a video; a reload that needs it starts it then. When no monitor shows
  a WE window, the engine pauses WE, so a running WE costs nothing. WE's
  own `-control pause` does nothing to `-playInWindow` windows (measured
  like its mute, see "Volume and mute"), so the engine stops WE's
  renderers with SIGSTOP (`wallpaper64.exe` and its Chromium's `--type=`
  subprocesses; Wine's services keep running) and continues them with
  SIGCONT. Measured: the frames froze, WE took no CPU, the card went from
  ~32 W to 24 W, and after SIGCONT WE played on with no restart
  (2026-11-23). Every `-control` command continues WE first (a stopped WE
  never takes it; the next tick pauses it again), and the engine continues
  it on exit and on start (one killed while WE was stopped). Only with the
  private stage: nothing there pings its clients, while a desktop's
  compositor could flag a stopped window as not responding, so with a
  desktop stage a paused window's hidden output stops rendering first
(`Stage::rest`: Hyprland's DPMS of `RP-<output>`, Sway's `output ... power
off`): the compositor neither composites nor captures it (HDMI-A-1's window
resting: the card 83.5 W -> 75.4 W, Hyprland 5.1% -> 3.4% of a core), but
WE renders on (XWayland paces a window without frame callbacks on a
timer). Once every window rests, WE is stopped as on the private stage:
with Hyprland's ANR dialog on (3 missed pings) no "not responding" dialog
came in 100 s with WE stopped, the card went from 76.0 W to 11.2 W, and
after SIGCONT the window played at 60 fps again (2026-11-29).

A paused monitor next to playing ones cannot stop WE (one process renders
every window), so WE renders its window small (`shrink_window`, 160x90,
see "WE's leftover window renders small") and full size again on resume;
for `REGROW` (4 s, WE loads it in 1-3 s) the monitor keeps its last frame
(the stage drops the window's frames; a desktop stage keeps its hidden
output dark). Measured on the private stage (2026-11-30): the 4K Angel
paused under the focused window, the sundial playing on DP-1: the card
81.9 W -> 43.1 W, DP-1 at 60 fps; on resume HDMI-A-1 was back at 60 fps
and 80.3 W. Pausing is
  per renderer: each mpv pauses when every monitor it feeds is paused, WE
  when every monitor showing one of its windows is.
- **WE's leftover window renders small.** WE's window of a monitor that
  now plays a video (or shows another monitor's window) cannot be closed,
  and WE kept rendering it at the monitor's size, shown nowhere. The
  engine asks WE to open the same wallpaper in it again at 160x90
  (`shrink_window`), and the stage drops its frames (`set_idle`). Resizing
  the window from the stage did nothing: Wine's Wayland window went on
  committing 1912x1046 buffers. Growing back needs the path spelled
  differently (`...\.\project.json`): WE ignores a request for the
  wallpaper its window already shows, size included, and the window stayed
  160x90 (0 fps on its monitor). Measured (2026-11-29, 30 s averages): 4K
  Angel 2582043403 on HDMI-A-1 rendered at full size next to the sundial,
  then shrunk while HDMI-A-1 played a video in mpv: the card 80.3 W ->
  74.8 W, WE's GPU share 24-34% -> 13-19%.
- **Falls back to WE**: without mpv on PATH, with a desktop stage (mpv
  needs the stage's Wayland socket), with `video_player: "we"`, or when mpv
  cannot be started.

`--vo=dmabuf-wayland` (decoded frames handed to the compositor as they are)
was not used: the stage forwards one buffer per monitor to a layer surface,
and `--vo=gpu` already costs 1.85% of a core.

Verified on a nested Sway (2026-11-23, `RUSTPAPER_NO_WE=1` and once
without it, all monitors on videos: WE was left alone): video moving
between screenshots; switching videos in place; a killed mpv restarted;
pause under a fullscreen window (mpv 0% CPU) and play after it closed, per
monitor; two outputs with one video sharing one mpv, two videos with an
mpv each; the nested lock screen showing the video live and unlocking;
mpv gone after the engine was killed with SIGKILL.

## The desktop stage on Hyprland

The original stage, still available (`--stage desktop`, or `auto` without
WE's launch option). Per monitor:

1. **Headless output.** A headless Hyprland output `RP-<output>` is created
   at the monitor's pixel size, scale 1. A workspace rule pins workspace
   `rustpaper-<output>` as its default *before* it is created, so the output
   opens straight on it. Hyprland only renders windows on a visible
   workspace, and only rendered windows can be captured: when a headless
   output showed another workspace, the capture stalled at 0 fps.
2. **WE window.** WE plays the wallpaper in window `rustpaper-<output>`
   (`we.rs`). The engine starts a second `wallpaper64.exe` inside the running
   WE's Steam Runtime container (`nsenter` into its user + mount namespaces,
   with its environment) to send `-control openWallpaper -file Z:\...
   -playInWindow rustpaper-<output> -width W -height H`. A window rule
   matching that title sends it to the workspace with
   `fullscreen_state = '2 0'`, no focus and no animation:
   - fullscreen for the compositor only (internal 2, client 0). Told it was
     fullscreen, the Wine window kept leaving it (tiled at 1896x1026, every
     couple of seconds);
   - no animation: the fullscreen grow resized the capture every frame, and
     GBM refused one of the odd sizes (3649x2051).
3. **Mirror** (`mirror.rs`). The window is found by title through
   `ext-foreign-toplevel-list-v1` and captured with `ext-image-copy-capture-v1`
   (window source from `ext-foreign-toplevel-image-capture-source-v1`) into
   GBM dmabufs (`gbm.rs`) allocated on the device the compositor names. Each
   filled buffer is attached as-is to a `zwlr-layer-shell` surface (layer
   Bottom, namespace `rustpaper`, empty input region) on the monitor, scaled
   to the logical size with `wp_viewporter`. The compositor answers a capture
   only when the window has new content, so WE paces the loop. There is no GL
   context and no CPU copy.

**Config reloads.** A Hyprland config reload drops every rule added at
runtime: window rules, workspace pins, headless output modes. Omarchy
reloads on every theme switch, which "Theme from wallpaper" triggers. The
adapter listens on Hyprland's event socket (`.socket2.sock`,
`configreloaded>>`) and re-applies the stage.
- Verified with `hyprctl reload`: the stage was restored and ended at the
  right sizes.
- Hyprland animates WE's windows in the instant of the reload, before any
  client can react: a 1-2 s zoom (7680x4320 down to 3840x2160 in the
  capture).
- The fix is to put the same rules in the Hyprland config, where reloads
  keep them, through a file that `hyprland.lua` would `require`. That means
  editing the user's config, so it is not done automatically.

## The sandbox (`launch.rs`)

Workshop wallpapers run code inside WE (SceneScript, `web` wallpapers'
Chromium), as on Windows. Under Proton, `Z:` is the container's root, and
Steam's runtime container (pressure-vessel) shares the whole home by
default: in WE's mount namespace `/home` was mounted as is, so a wallpaper
could read `~/.ssh` or a browser profile through `Z:\home\...`.

The launch option therefore starts WE with `PRESSURE_VESSEL_SHARE_HOME=0`
(state.json `sandbox`, on by default; the selector's Settings page).
pressure-vessel then mounts a private home
(`~/.var/app/com.steampowered.App431960`) over `/home/<user>` and shares
only what Steam needs (its install, WE's install, prefix and shader cache)
plus what we list in `PRESSURE_VESSEL_FILESYSTEMS_RW` / `_RO`:
`we::cache_dir()` (`~/.cache/rustpaper`: the media DLL and its files, the
helper .exe, the .bat files of `applyProperties`; read-write), WE's install
(read-write: WE writes its config.json) and the wallpaper folders (Workshop
content, the test corpus; read-only), plus the folders of wallpapers
outside them that the engine plays (`rustpaper <dir>`; the engine lists
them in `$XDG_RUNTIME_DIR/rustpaper/sandbox-share` before WE starts,
read-only, and WE's `RUSTPAPER_SANDBOX_SHARED` names them, so a WE whose
sandbox lacks one is restarted). `RUSTPAPER_SANDBOX=1` marks a WE
started that way; like the audio driver, a running WE that does not match
the setting is restarted through Steam (`sandbox_mismatch`).

Measured (2026-11-29, GE-Proton 11-13, SteamLinuxRuntime_4): with the
sandbox, `/proc/<WE>/root/home/<user>` held only `.cache`, `.config`,
`.local` and `.var` (the private home and the shared Steam paths), and
`~/.ssh` was gone; the wallpaper, web clicks (the helper) and the media
integration (its DLL logged its start) worked as before, and turning the
setting off and on restarted WE accordingly.

A wallpaper outside the Workshop, verified: a copy of 2582043403 in
`~/rp-outside-test/angel` (a home folder the sandbox hides) played with the
sandbox on, its folder in WE's `PRESSURE_VESSEL_FILESYSTEMS_RO`.

**Without network** (state.json `offline`, off by default; the selector's
"Network" switch, only with the sandbox). `we-launch` enters a user
namespace that maps the user to itself and a network namespace of its own
with only loopback (brought up), then execs Steam's command;
pressure-vessel's bwrap nests its own user namespace inside (checked
beforehand: `unshare --user --net --map-current-user` then bwrap ran, and
curl found no network). Everything WE needs locally goes over path
sockets, which network namespaces do not separate: X (libX11 falls back
from the abstract socket to `/tmp/.X11-unix`), Wayland, PipeWire,
wineserver, Steam's IPC. `RUSTPAPER_OFFLINE` marks such a WE ("failed" when
the namespaces could not be made: then it runs with network and is not
restarted again for it). Verified (2026-11-29): WE in a network namespace
of its own (`/proc/<WE>/net/dev`: `lo` only), both wallpapers at 60 fps;
turning it off restarted WE back on the host's network. Web wallpapers
that fetch feeds or weather show nothing new then.

What it does not cover: Steam's own files stay visible (pressure-vessel
always shares Steam's install, which holds its login data), and so do
`/tmp`, `/mnt`, `/media`, `/srv` and `/opt` (pressure-vessel has no switch
for them; the X sockets live in `/tmp`). The selector says so next to the
switch.

## WE's configuration

`we::prepare_config` edits WE's `config.json` (one-time backup:
`config.json.rustpaper-backup`) and restarts WE when something changed. The
edit happens while WE is stopped, because a running WE rewrites its config
on exit:

- `safemode: false`. WE sets it while running and clears it on a clean exit;
  after a crash, the next start shows a "Safe Start" dialog that blocks every
  `-control` command.
- `playbackfullscreen`, `playbackmaximized` and `playbackfocus: run`. Every
  wallpaper window is a fullscreen app to WE, so with two monitors each one
  paused the other (DP-1 went 60 -> 29 -> 0 fps). The engine applies the
  user's Playback rules itself.
- The user's **quality settings** (the Performance tab: fps, msaa,
  resolution, postprocessing, shadows, volumetrics, reflection, preset;
  `rustpaper_core::performance`, sanitized to WE's own values). On reload,
  `we::needs_restart` compares them with WE's config and restarts WE when
  they differ.
  - Verified: FPS 24 saved -> reload -> WE restarted with `fps: 24`,
    `preset: custom`, windows back in ~30 s.

WE's own windows (UI, dialogs) are moved to `special:rustpaper-we` and never
take focus.

## Properties and sound

The selector's property values go to WE with
`-control applyProperties -location <window> -properties RAW~({...})~END`,
3 s after the wallpaper was requested (the window may still show the
previous wallpaper while the new one loads with its defaults).
- **No `-location`**: WE applies them to its desktop wallpapers only.
- **Passed as an argument**: Wine rebuilds the Windows command line with the
  JSON's quotes escaped (`\"`), and WE, which reads the raw line between
  `RAW~(` and `)~END`, rejected it (exit code 4).
- **What works**: the line goes into a .bat run by `cmd.exe`, which keeps it
  as written. String values that cannot survive cmd's quoting (quotes,
  control characters, non-ASCII) are left out, and `%` is doubled.
- **Verified** with Lonely Cat 3299228616: `{"clockcolor":"1 0 0"}` turned its
  clock red.

**Volume and mute.** WE has no volume command, and its `-control
mute|unmute` (like `pause|play`) does nothing to `-playInWindow` windows:
with a scene playing music, the stream's peak stayed ~3400 after each one,
also with `-location <window>` or `-monitor 0`, on Wine's X11 and Wayland
drivers alike (2026-11-23; the selector's volume 0 had never muted WE). So
the watchdog sets WE's audio streams (`application.name` "Wallpaper
Engine") in the user's sound server through `pactl` (`audio.rs`): the
user's volume, muted at 0 and while no monitor shows a WE window (a window
a video in mpv left behind keeps playing its old wallpaper, music
included). WE opens a stream per wallpaper, so one `pactl subscribe`
watches the sink inputs and the streams are listed again after a new or
changed one, or a new volume. Listing them every tick (2 s) had made ~187k
pactl connections in 4.6 days.

**Default audio drivers.** The launch option (`launch.rs`) gives WE Wine's ALSA
driver (`WINEDLLOVERRIDES=winepulse.drv=d`), or no audio driver at all at
volume 0 (`winepulse.drv=d;winealsa.drv=d`: no stream). Through winepulse,
a WE the watchdog paused (SIGSTOP, `we::set_paused`; e.g. the whole time a
video wallpaper plays in mpv) with its stream open made pipewire-pulse
1.6.9 grow by the stream's rate (float32 2ch 48 kHz; measured ~440 kB/s,
~40 MB in 90 s): 37 GB in 4.6 days, returned only by restarting
pipewire-pulse. The same stream with WE running stayed flat, and through
winealsa (which the Steam runtime routes to pipewire-pulse too, as "ALSA
plug-in [wine64-preloader]") it stayed flat paused as well (90 s each,
2026-11-27). That stream no longer carries WE's name; `audio.rs` finds it
by `application.process.id`, WE's host pid. A WE with another driver than
the volume calls for (started before, or the volume went to or from 0) is
restarted through Steam, once per engine start or volume change.

**Audio-reactive wallpapers (opt-in).** In Settings → Wallpaper Engine,
enable Audio-reactive wallpapers. Keep WE's audio input set to Default.
The Steam launch option allows winepulse and sets
`PULSE_SOURCE=@DEFAULT_MONITOR@` only for WE. The wallpaper can analyze
everything playing on the default output, including calls, even at
wallpaper volume 0. Other applications keep their current routing. Apps
playing exclusively on another output are outside this mix.

On GE-Proton with PipeWire the loopback stream was pinned to its sink
(`node.dont-reconnect`, `pactl move-source-output` returned Invalid argument).
The existing subscription watches server changes. When the new default
sink persists for two watchdog ticks, Rustpaper restarts WE to reopen
loopback only if a current WE project declares
`general.supportsaudioprocessing`. Expect a short visual interruption. No output name is configured.

To avoid the memory growth above, WE stays running when paused in this
mode. The watchdog shrinks idle windows and mutes playback. Capture can
continue and paused power use may be higher. The switch defaults to off.

## Measurements

### Both stages, 2026-11-29 (RTX 4060 Ti, Hyprland 0.56.2)

Angel 2582043403 on HDMI-A-1 (3840x2160, scale 1.5) plus the sundial
3496849678 on DP-1 (1920x1080), 20 s averages, the same session (the GPU
figures include the desktop's own apps; the engine was a debug build):

| | CPU (% of a core) | GPU util | GPU power | fps |
|---|---|---|---|---|
| private stage, Wine's Wayland driver | WE 6.5% + Hyprland 5.2% + engine 2.8% + Xwayland 0% | 46% | 81.3 W | 59.4 / 59.3 |
| desktop stage (WE on the user's XWayland) | WE **85.7%** + Hyprland 5.1% + Xwayland 2.8% + engine 0.9% | 43% | 83.5 W | 39.5 / 39.1 |

- The private stage plays both at 60 fps where the desktop stage reached
  39, and WE takes a thirteenth of the CPU: the capture paces the desktop
  stage, and WE renders through Wine's X11 driver there (offscreen child
  window, copies; see "Wine's X11 or Wayland driver").

### Desktop stage, 2026-11-22 (RTX 4060 Ti, Hyprland 0.56.2)

Jinx 3078285611 on HDMI-A-1 (3840x2160, scale 1.5) plus Lonely Cat 3299228616
on DP-1 (1920x1080), 20 s averages:

| | CPU | GPU util | GPU power | fps |
|---|---|---|---|---|
| old native renderer (same two wallpapers) | rustpaper 21.9% + Hyprland 2.7% | 43% | 70 W | 60 / 60 |
| WE + mirror (dmabuf) | WE 14.5% + Hyprland 6.9% + Xwayland 1.9% + mirror 0.3% | 69% | 105 W | 60 / 60 |
| WE + mirror, shm buffers (4K) | Hyprland **46%** + WE 17% | 93% | 108 W | 60 / 60 |
| WE idle, no wallpaper window | ~0% | 19% | 18 W | - |

- CPU is on par with the old renderer. The GPU costs about 35 W more: WE's
  own rendering, Hyprland compositing the headless outputs, and the copy.
- shm buffers made the compositor read every frame back to RAM: a single
  1080p60 mirror took Hyprland from 2.8% to 23% CPU (dmabuf: 3.1%).
- RAM: `wallpaper64.exe` takes 0.9 to 1.2 GiB with two wallpapers.

## Known gaps

- **Pointer with desktop stages**: synthetic X events (see "Pointer"): the
  sundial follows the cursor; clicks on web wallpapers there were not tried
  (they need the helper, see "Clicks on web wallpapers").
- **No keyboard input** reaches WE's windows (WE's wallpapers rarely use
  it).
- **Video wallpapers in mpv**: property values of video wallpapers are not
  mapped to mpv: none of the 30 video wallpapers installed here declares
  anything but `schemecolor`, so alignment and playback rate would have
  been guesses; videos cover the monitor.
- **Degraded WE** is found by its windows' rate (`health.rs`); a window
  black at a normal rate is not.
- **Leftovers of desktop stages**: their headless outputs and WE windows
  stay after the last engine exits (stopped, so they cost nothing); the
  next engine reuses them. The private stage leaves nothing behind (its
  XWayland dies with the engine, and WE with it).
- **Untrusted code.** SceneScript and web wallpapers run inside WE as they do
  on Windows. The sandbox (above) hides the home and can cut the network,
  but Steam's files, `/tmp`, `/mnt`, `/media`, `/srv` and `/opt` stay
  visible.
