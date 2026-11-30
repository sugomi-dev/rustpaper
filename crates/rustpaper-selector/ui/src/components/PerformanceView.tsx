// The Performance page, like Wallpaper Engine's own: quality settings (WE's
// presets and each setting; the engine restarts WE with them), what plays
// video wallpapers (mpv or Wallpaper Engine) and Playback rules (what the
// engine pauses on). Drawn from the data the backend sends (rustpaper-core
// performance.rs): a new WE setting needs no UI code. How WE runs (launch
// option, stage, sandbox) is on the Settings page.
import { useEffect, useRef, useState } from "react";
import type { PerformanceView as View, Playback, PlaybackAction, QualitySetting, SettingValue, VideoPlayer } from "../api/schemas";
import { api } from "../api/tauri";
import { errorText, toast } from "../store/toast";
import { PageHeader, Section, Segmented, SettingRow, Switch, field } from "./common";

const PRESET_LABEL: Record<string, string> = { low: "Low", medium: "Medium", high: "High", ultra: "Ultra", custom: "Custom" };

/// A quality change restarts Wallpaper Engine: one restart per burst of edits.
const SAVE_DELAY_MS = 900;

function QualityControl({ s, value, set }: { s: QualitySetting; value: SettingValue; set: (v: SettingValue) => void }) {
  switch (s.kind) {
    case "select":
      // a few short options side by side; longer lists stay a menu
      if (s.options.length <= 4)
        return <Segmented label={s.label} value={String(value)} options={s.options} onChange={set} />;
      return (
        <select className={`${field} min-w-44`} aria-label={s.label} value={String(value)} onChange={(e) => set(e.currentTarget.value)}>
          {s.options.map(([v, label]) => (
            <option key={v} value={v}>
              {label}
            </option>
          ))}
        </select>
      );
    case "slider": {
      const n = Number(value);
      return (
        <div className="flex items-center gap-3">
          <input
            type="range"
            aria-label={s.label}
            className="w-56"
            min={s.min}
            max={s.max}
            step={s.step}
            value={n}
            onChange={(e) => set(Number(e.currentTarget.value))}
          />
          <span className="w-10 tabular-nums text-sub">{n}</span>
          {s.key === "fps" && n > 30 && <span className="text-[0.72rem] text-yellow">High FPS costs a lot of GPU</span>}
        </div>
      );
    }
    case "toggle":
      return (
        <Switch label={s.label} checked={!!value} onChange={set} />
      );
  }
}

/// The preset these values match (what WE's UI shows), else "custom".
function presetOf(view: View, values: Record<string, SettingValue>): string {
  const match = view.presets.find((p) => Object.entries(p.values).every(([k, v]) => values[k] === v));
  return match?.name ?? "custom";
}

export function PerformanceView() {
  const [view, setView] = useState<View | null>(null);
  const [values, setValues] = useState<Record<string, SettingValue>>({});
  const [playback, setPlaybackState] = useState<Playback | null>(null);
  const [videoPlayer, setVideoPlayerState] = useState<VideoPlayer>("we");
  const [error, setError] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

  useEffect(() => {
    api.getPerformance().then(
      (v) => {
        setView(v);
        setValues(v.values);
        setPlaybackState(v.playback);
        setVideoPlayerState(v.video_player);
      },
      (e) => setError(errorText(e)),
    );
  }, []);
  useEffect(() => () => clearTimeout(timer.current), []);

  if (error) return <div className="p-6 text-sub">Failed to load: {error}</div>;
  if (!view || !playback) return <div className="p-6 text-sub">Loading…</div>;

  const saveQuality = (next: Record<string, SettingValue>) => {
    setValues(next);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      api.setPerformance(next).then(
        () => toast("Quality saved: Wallpaper Engine restarts with it"),
        (e) => toast(`Error: ${errorText(e)}`),
      );
    }, SAVE_DELAY_MS);
  };

  const setAction = (key: keyof Playback, action: PlaybackAction) => {
    const next = { ...playback, [key]: action };
    setPlaybackState(next);
    api.setPlayback(next).then(
      () => toast("Playback rules saved"),
      (e) => toast(`Error: ${errorText(e)}`),
    );
  };

  const setVideoPlayer = (player: VideoPlayer) => {
    setVideoPlayerState(player);
    api.setVideoPlayer(player).then(
      () => toast(player === "mpv" ? "Video wallpapers play in mpv" : "Video wallpapers play in Wallpaper Engine"),
      (e) => toast(`Error: ${errorText(e)}`),
    );
  };

  const preset = presetOf(view, values);
  return (
    <div className="min-w-0 flex-1 overflow-y-auto">
      <PageHeader title="Performance" />
      <div className="max-w-3xl px-6 pb-8">
        <Section
          title="Quality"
          note="Wallpaper Engine's own quality settings. Changing them restarts Wallpaper Engine (a few seconds without wallpaper)."
        >
          <SettingRow
            label="Preset"
            hint={preset === "custom" ? "Custom: the settings below match no preset." : "Wallpaper Engine's presets set every setting below."}
          >
            <Segmented
              label="Preset"
              value={preset}
              options={view.presets.map((p) => [p.name, PRESET_LABEL[p.name] ?? p.name])}
              onChange={(name) => {
                const p = view.presets.find((q) => q.name === name);
                if (p) saveQuality({ ...values, ...p.values });
              }}
            />
          </SettingRow>
          {view.settings.map((s) => (
            <SettingRow key={s.key} label={s.label} hint={s.hint}>
              <QualityControl s={s} value={values[s.key] ?? s.default} set={(v) => saveQuality({ ...values, [s.key]: v })} />
            </SettingRow>
          ))}
        </Section>
        <Section
          title="Video wallpapers"
          note="Wallpaper Engine decodes videos on the CPU under Proton; mpv uses the GPU's video decoder for the same picture at a fraction of the cost. Scenes and web wallpapers always play in Wallpaper Engine."
        >
          <SettingRow
            label="Play videos with"
            hint={
              view.mpv_installed
                ? "mpv needs the private stage (rustpaper setup-steam); otherwise Wallpaper Engine plays them."
                : "mpv is not installed: install it (e.g. pacman -S mpv) to use it. Until then Wallpaper Engine plays videos."
            }
          >
            <select
              className={`${field} min-w-44`}
              aria-label="Play videos with"
              value={videoPlayer}
              onChange={(e) => setVideoPlayer(e.currentTarget.value as VideoPlayer)}
            >
              <option value="mpv">mpv (hardware decoding)</option>
              <option value="we">Wallpaper Engine</option>
            </select>
          </SettingRow>
        </Section>
        <Section
          title="Playback"
          note="When to pause the wallpaper on a monitor. Paused, it costs nothing; Wallpaper Engine itself pauses when every monitor is paused."
        >
          {view.playback_settings.map((s) => (
            <SettingRow key={s.key} label={s.label} hint={s.hint}>
              <Segmented
                label={s.label}
                value={playback[s.key]}
                options={[
                  ["run", "Keep running"],
                  ["pause", "Pause"],
                ]}
                onChange={(a) => setAction(s.key, a)}
              />
            </SettingRow>
          ))}
        </Section>
      </div>
    </div>
  );
}
