import { useEffect, useState, type ReactNode } from "react";
import logo from "./assets/logo.svg";
import { Toast } from "./components/common";
import { LibraryView } from "./components/LibraryView";
import { PerformanceView } from "./components/PerformanceView";
import { SettingsView } from "./components/SettingsView";
import { WorkshopView } from "./components/WorkshopView";
import { useLibrary } from "./store/library";
import { useRoles } from "./store/roles";
import { useSettings, volumeText } from "./store/settings";
import { errorText, toast } from "./store/toast";
import { api, onThemeChanged, onWallpaperTheme } from "./api/tauri";
import { applyTheme } from "./lib/theme";

type Tab = "library" | "store" | "performance" | "settings";

/// How often the sidebar asks whether the engine runs.
const STATUS_POLL_MS = 5000;

const stroke = { fill: "none", stroke: "currentColor", strokeWidth: 2, strokeLinecap: "round", strokeLinejoin: "round" } as const;

const ICONS: Record<Tab, ReactNode> = {
  library: (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" {...stroke}>
      <rect x="3" y="3" width="7" height="7" rx="1.5" />
      <rect x="14" y="3" width="7" height="7" rx="1.5" />
      <rect x="3" y="14" width="7" height="7" rx="1.5" />
      <rect x="14" y="14" width="7" height="7" rx="1.5" />
    </svg>
  ),
  store: (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" {...stroke}>
      <path d="M12 3v12M7 10l5 5 5-5M4 19h16" />
    </svg>
  ),
  performance: (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" {...stroke}>
      <path d="M4 18a8 8 0 1116 0M12 18l4-6" />
    </svg>
  ),
  settings: (
    <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" {...stroke}>
      <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12" />
      <circle cx="16" cy="6" r="2" />
      <circle cx="10" cy="12" r="2" />
      <circle cx="18" cy="18" r="2" />
    </svg>
  ),
};

const NAV: [Tab, string, string][] = [
  ["library", "Library", "Your wallpapers: pick one, customize it, choose where it shows"],
  ["store", "Workshop", "Browse and subscribe on the Steam Workshop (needs Steam running)"],
  ["performance", "Performance", "Quality and playback settings, like Wallpaper Engine's"],
  ["settings", "Settings", "Start on login, lock screen, screensaver, how Wallpaper Engine runs"],
];

function VolumeSlider() {
  const { volume, setVolume } = useSettings();
  const [shown, setShown] = useState(volume);
  useEffect(() => setShown(volume), [volume]);
  return (
    <label className="flex items-center gap-2 text-xs text-sub" title="Volume of the wallpapers' own music and sounds (0 = muted)">
      <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true" className="flex-none" {...stroke}>
        <path d="M11 5L6 9H3v6h3l5 4z" />
        {shown > 0 && <path d="M15.5 8.5a5 5 0 010 7" />}
      </svg>
      <span className="sr-only">Volume</span>
      <input
        type="range"
        className="min-w-0 flex-1"
        min={0}
        max={100}
        step={5}
        value={shown}
        aria-valuetext={volumeText(shown)}
        // the label follows the drag; the engine restarts only on release
        onChange={(e) => setShown(Number(e.currentTarget.value))}
        onPointerUp={(e) => setVolume(Number(e.currentTarget.value))}
        onKeyUp={(e) => setVolume(Number(e.currentTarget.value))}
      />
      <span className="w-9 text-right tabular-nums">{shown === 0 ? "Muted" : `${shown}%`}</span>
    </label>
  );
}

/// Whether an engine shows the wallpapers (the service may be stopped, or
/// not started yet).
function EngineStatus() {
  const [running, setRunning] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    const poll = () =>
      api.engineStatus().then(
        (r) => live && setRunning(r),
        () => live && setRunning(null),
      );
    void poll();
    const timer = setInterval(poll, STATUS_POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, []);
  if (running === null) return null;
  return (
    <div className="flex items-center gap-2 text-[0.8rem]" title={running ? "The wallpapers are on screen" : "No engine runs: apply a wallpaper to start it"}>
      <span aria-hidden="true" className={`size-2 rounded-full ${running ? "bg-green" : "bg-surface"}`} />
      <span className="font-medium">{running ? "Engine running" : "Engine stopped"}</span>
    </div>
  );
}

function Sidebar({ tab, setTab }: { tab: Tab; setTab: (t: Tab) => void }) {
  const count = useLibrary((s) => s.wallpapers.length);
  return (
    // No title bar under Hyprland (tauri.conf.json `decorations: false`): the
    // sidebar's empty parts drag the window when it floats.
    <nav data-tauri-drag-region aria-label="Sections" className="flex w-[212px] flex-none flex-col gap-1 border-r border-line bg-bar px-3 py-4 select-none">
      <div data-tauri-drag-region className="flex items-center gap-2.5 px-2 pb-5">
        <img src={logo} alt="" width={28} height={28} className="size-7" />
        <span data-tauri-drag-region className="font-brand text-[1.05rem] font-extrabold tracking-tight italic">
          rustpaper
        </span>
      </div>
      {NAV.map(([t, label, title]) => (
        <button
          key={t}
          title={title}
          aria-current={tab === t ? "page" : undefined}
          onClick={() => setTab(t)}
          className={`flex h-10 cursor-pointer items-center gap-3 rounded-lg px-3 text-left text-sm font-medium ${tab === t ? "bg-card text-fg" : "text-sub hover:text-fg"}`}
        >
          {ICONS[t]}
          <span className="flex-1">{label}</span>
          {t === "library" && count > 0 && <span className="text-xs text-sub tabular-nums">{count}</span>}
        </button>
      ))}
      <span data-tauri-drag-region className="flex-1" />
      <div className="flex flex-col gap-3 rounded-xl bg-bg p-3">
        <EngineStatus />
        <VolumeSlider />
      </div>
    </nav>
  );
}

export function App() {
  const [tab, setTab] = useState<Tab>("library");

  useEffect(() => {
    // follow the Omarchy theme (and its switches); defaults elsewhere
    api.getTheme().then(applyTheme, () => {});
    const unlisten = onThemeChanged(applyTheme);
    const unlistenWallpaper = onWallpaperTheme((err) => toast(err ? `Theme: ${err}` : "Desktop theme updated"));
    return () => {
      void unlisten.then((f) => f());
      void unlistenWallpaper.then((f) => f());
    };
  }, []);

  useEffect(() => {
    api.desktopInfo().then((d) => d.start_tab && setTab(d.start_tab), () => {});
  }, []);

  useEffect(() => {
    // settings first: the panel reopens the last applied wallpaper
    (async () => {
      try {
        await useSettings.getState().load();
        await useLibrary.getState().load();
        void useRoles.getState().load();
        const last = useSettings.getState().lastId;
        if (last && useLibrary.getState().wallpapers.some((w) => w.id === last)) useLibrary.getState().select(last);
      } catch (e) {
        toast(errorText(e));
      }
    })();
  }, []);

  const showTab = (t: Tab) => {
    setTab(t);
    // back to the Library: pick up downloads finished in the store
    if (t === "library") useLibrary.getState().reload().catch((e) => toast(errorText(e)));
  };

  return (
    <div className="flex h-full">
      <Sidebar tab={tab} setTab={showTab} />
      <main className="flex min-w-0 flex-1">
        {tab === "library" ? (
          <LibraryView />
        ) : tab === "store" ? (
          <WorkshopView onApplied={() => showTab("library")} />
        ) : tab === "performance" ? (
          <PerformanceView />
        ) : (
          <SettingsView />
        )}
      </main>
      <Toast />
    </div>
  );
}
