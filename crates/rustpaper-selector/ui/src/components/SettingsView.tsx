// The Settings page: what Rustpaper does with the session (start on login,
// the animated lock screen, the desktop theme from the wallpaper), the
// screensaver, and how Rustpaper runs Wallpaper Engine (its Steam launch
// option, stage, sandbox, network, Wine's Wayland driver). What WE renders
// and when it pauses is the Performance page.
import { useEffect, useState } from "react";
import type { PerformanceView as View, StageChoice } from "../api/schemas";
import { api } from "../api/tauri";
import { useRoles } from "../store/roles";
import { useSettings } from "../store/settings";
import { errorText, toast } from "../store/toast";
import { Button, PageHeader, Section, SettingRow, Switch, field } from "./common";

function GeneralSection() {
  const s = useSettings();
  return (
    <Section title="General" note="What Rustpaper does with your session.">
      <SettingRow label="Start on login" hint="Runs the wallpaper as a systemd user service (rustpaper.service) that starts with your session.">
        <Switch label="Start on login" checked={s.autostart} onChange={(on) => void s.setAutostart(on)} />
      </SettingRow>
      <SettingRow
        label="Animated lock screen"
        hint="The lock screen shows the live wallpaper behind the password prompt. Your desktop's lock key, idle lock and lock before suspend use Rustpaper's lock screen; off gives them back to the desktop's own."
      >
        <Switch label="Animated lock screen" checked={s.animatedLock} onChange={(on) => void s.setAnimatedLock(on)} />
      </SettingRow>
      {s.omarchy && (
        <SettingRow
          label="Theme from wallpaper"
          hint="Every applied wallpaper also themes the whole desktop: an Omarchy theme from its colors (like Aether)."
        >
          <Switch label="Theme from wallpaper" checked={s.wallpaperTheme} onChange={(on) => void s.setWallpaperTheme(on)} />
        </SettingRow>
      )}
    </Section>
  );
}

/// The screensaver switch and its delay (which wallpaper each monitor
/// shows is chosen in the Library: Apply → Screensaver).
function ScreensaverSection() {
  const { roles, load, setScreensaver } = useRoles();
  const [minutes, setMinutes] = useState<string | null>(null);
  useEffect(() => {
    if (!roles) void load();
  }, [roles, load]);
  if (!roles) return null;
  const s = roles.screensaver;
  const shown = minutes ?? String(Math.round(s.seconds / 6) / 10);
  const commit = (enabled: boolean, text: string) => {
    const m = Number(text.replace(",", "."));
    const secs = Number.isFinite(m) && m > 0 ? Math.round(m * 60) : s.seconds;
    setMinutes(null);
    void setScreensaver(enabled, secs);
  };
  return (
    <Section
      title="Screensaver"
      note="After this long without input, each monitor shows its screensaver wallpaper over your windows; any key or the mouse ends it. Pick the wallpapers in the Library (Apply → Screensaver); without one, a monitor shows its desktop wallpaper. While on, it replaces Omarchy's screensaver."
    >
      <SettingRow label="Screensaver" hint="Idle inhibitors (a playing video) hold it off.">
        <Switch label="Screensaver" checked={s.enabled} onChange={(on) => commit(on, shown)} />
      </SettingRow>
      <SettingRow label="Start after" hint="Minutes without input.">
        <label className="flex items-center gap-2 text-sm text-sub">
          <input
            className={`${field} w-20`}
            inputMode="decimal"
            aria-label="Minutes before the screensaver"
            value={shown}
            disabled={!s.enabled}
            onChange={(e) => setMinutes(e.currentTarget.value)}
            onBlur={() => minutes !== null && commit(s.enabled, minutes)}
            onKeyDown={(e) => e.key === "Enter" && commit(s.enabled, shown)}
          />
          minutes
        </label>
      </SettingRow>
    </Section>
  );
}

const STAGE_LABEL: Record<StageChoice, string> = {
  auto: "Automatic",
  private: "Private stage",
  desktop: "Desktop stage",
};

/// What the sandbox leaves visible (docs/ENGINE.md, "The sandbox"): Steam's
/// runtime has no switch for these.
export const SANDBOX_LIMITS =
  "It still sees Steam's own files (including your Steam login), /tmp, /mnt, /media, /srv and /opt.";

/// How Rustpaper runs Wallpaper Engine: its Steam launch option (what the
/// private stage and the sandbox need), where its windows live, and its
/// sandbox.
export function WallpaperEngineSection({ view }: { view: View }) {
  const [launch, setLaunch] = useState(view.launch_option);
  const [stage, setStageState] = useState<StageChoice>(view.stage);
  const [reactive, setReactive] = useState(view.audio_reactive);
  const [sandbox, setSandboxState] = useState(view.sandbox);
  const [offline, setOfflineState] = useState(view.offline);
  const [busy, setBusy] = useState(false);

  const setupSteam = async () => {
    setBusy(true);
    toast("Setting Wallpaper Engine's launch option (Steam closes and reopens)…");
    try {
      await api.setupSteam();
      setLaunch((await api.getPerformance()).launch_option);
      toast("Launch option set: Wallpaper Engine moves to the private stage");
    } catch (e) {
      toast(`Error: ${errorText(e)}`);
    } finally {
      setBusy(false);
    }
  };
  const changeStage = (next: StageChoice) => {
    setStageState(next);
    api.setStage(next).then(
      () => toast(`Stage: ${STAGE_LABEL[next]} (the wallpaper restarts)`),
      (e) => toast(`Error: ${errorText(e)}`),
    );
  };
  const changeReactive = (next: boolean) => {
    setReactive(next);
    api.setAudioReactive(next).then(
      () => toast("Wallpaper Engine restarts to change audio capture"),
      (e) => {
        setReactive(!next);
        toast(`Error: ${errorText(e)}`);
      },
    );
  };
  const changeSandbox = (next: boolean) => {
    setSandboxState(next);
    api.setSandbox(next).then(
      () => toast(next ? "Sandbox on: Wallpaper Engine restarts in it" : "Sandbox off: Wallpaper Engine restarts"),
      (e) => toast(`Error: ${errorText(e)}`),
    );
  };
  const changeOffline = (next: boolean) => {
    setOfflineState(next);
    api.setOffline(next).then(
      () =>
        toast(next ? "Network cut: Wallpaper Engine restarts without it" : "Network back: Wallpaper Engine restarts"),
      (e) => toast(`Error: ${errorText(e)}`),
    );
  };

  const launchHint = !launch.set
    ? "Not set: Wallpaper Engine runs on the desktop stage, without the sandbox. Setting it closes and reopens Steam."
    : launch.current
      ? `Set (${launch.engine}).`
      : `Set for another Rustpaper (${launch.engine}): set it up again to use this one.`;
  return (
    <Section
      title="Wallpaper Engine"
      note="How Rustpaper runs Wallpaper Engine. Its Steam launch option lets Rustpaper start it on the private stage (its own compositor, nothing on your desktop) and in its sandbox."
    >
      <SettingRow label="Steam launch option" hint={launchHint}>
        <div className="flex items-center gap-3">
          <span className={`text-sm ${launch.set && launch.current ? "text-green" : "text-yellow"}`}>
            {launch.set ? (launch.current ? "Set" : "Outdated") : "Not set"}
          </span>
          {!(launch.set && launch.current) && (
            <Button disabled={busy} onClick={() => void setupSteam()}>
              {busy ? "Setting up…" : "Set up Steam"}
            </Button>
          )}
        </div>
      </SettingRow>
      <SettingRow
        label="Stage"
        hint="Where Wallpaper Engine's windows live. Automatic picks the private stage once the launch option is set; the desktop stage puts them on hidden outputs of your compositor (Hyprland, Sway). Changing it restarts the wallpaper."
      >
        <select
          className={`${field} min-w-44`}
          aria-label="Stage"
          value={stage}
          onChange={(e) => changeStage(e.currentTarget.value as StageChoice)}
        >
          {(Object.keys(STAGE_LABEL) as StageChoice[]).map((s) => (
            <option key={s} value={s} disabled={s === "private" && !launch.set}>
              {STAGE_LABEL[s]}
            </option>
          ))}
        </select>
      </SettingRow>
      <SettingRow
        label="Audio-reactive wallpapers"
        hint={
          launch.current
            ? "Let Wallpaper Engine analyze everything playing on your default output, even when wallpaper volume is zero. Switching outputs restarts Wallpaper Engine. Paused wallpapers may use more power."
            : "Set up the Steam launch option for this version of Rustpaper first."
        }
      >
        <Switch label="Audio-reactive wallpapers" checked={reactive} disabled={!launch.current} onChange={changeReactive} />
      </SettingRow>
      <SettingRow
        label="Sandbox"
        hint={
          launch.set
            ? `Workshop wallpapers run code (scripts, web pages). In the sandbox Wallpaper Engine gets its own home folder: it sees the Steam library, not your files. ${SANDBOX_LIMITS} Changing it restarts Wallpaper Engine.`
            : "Needs the Steam launch option."
        }
      >
        <div className="flex items-center gap-3">
          <span className="text-sm text-sub">{sandbox ? "On" : "Off"}</span>
          <Switch label="Sandbox" checked={sandbox} disabled={!launch.set} onChange={changeSandbox} />
        </div>
      </SettingRow>
      <SettingRow
        label="Network"
        hint={
          launch.set && sandbox
            ? "Wallpaper Engine's network inside the sandbox. Cut it and wallpaper code can send nothing anywhere; web wallpapers that fetch feeds or weather show nothing new. Changing it restarts Wallpaper Engine."
            : "Needs the sandbox."
        }
      >
        <div className="flex items-center gap-3">
          <span className="text-sm text-sub">{offline ? "Cut" : "Allowed"}</span>
          <Switch label="Cut the network" checked={offline} disabled={!launch.set || !sandbox} onChange={changeOffline} />
        </div>
      </SettingRow>
    </Section>
  );
}

/// Opt-in: WE on Wine's Wayland driver (GE-Proton). Applying it closes and
/// reopens Steam, may download GE-Proton (about 600 MB) and restarts WE.
function WineWaylandSection({ initial }: { initial: boolean }) {
  const [on, setOn] = useState(initial);
  const [busy, setBusy] = useState(false);
  const change = async (next: boolean) => {
    setBusy(true);
    toast(
      next
        ? "Setting up GE-Proton (Steam restarts; the first time it may download ~600 MB)…"
        : "Back to Steam's Proton (Steam restarts)…",
    );
    try {
      const note = await api.setWineWayland(next);
      setOn(next);
      toast(note || (next ? "Wine's Wayland driver on" : "Wine's X11 driver back"));
    } catch (e) {
      toast(`Error: ${errorText(e)}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Section
      title="Wine's Wayland driver (advanced)"
      note="Runs Wallpaper Engine on GE-Proton with Wine's Wayland driver, so no XWayland copies its frames: about a quarter of the CPU (17.1% → 4.7% of a core, 4K + 1080p) and a little less power. On NVIDIA the GPU load stays the same. Applying it closes and reopens Steam, and the wallpaper pauses until Wallpaper Engine is back: about 2 minutes the first time (Steam updates its Wine prefix; GE-Proton may also need a ~600 MB download), under a minute after."
    >
      <SettingRow label="Wayland driver" hint="Off gives Wallpaper Engine back Steam's own Proton.">
        <div className="flex items-center gap-3">
          <span className="text-sm text-sub">{busy ? "Applying…" : on ? "On (GE-Proton)" : "Off"}</span>
          <Switch label="Wayland driver" checked={on} disabled={busy} onChange={(next) => void change(next)} />
        </div>
      </SettingRow>
    </Section>
  );
}

export function SettingsView() {
  const [view, setView] = useState<View | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.getPerformance().then(setView, (e) => setError(errorText(e)));
  }, []);
  return (
    <div className="min-w-0 flex-1 overflow-y-auto">
      <PageHeader title="Settings" />
      <div className="max-w-3xl px-6 pb-8">
        <GeneralSection />
        <ScreensaverSection />
        {error && <div className="mb-8 text-sm text-sub">Failed to load Wallpaper Engine's settings: {error}</div>}
        {view && (
          <>
            <WallpaperEngineSection view={view} />
            <WineWaylandSection initial={view.wine_wayland} />
          </>
        )}
      </div>
    </div>
  );
}
