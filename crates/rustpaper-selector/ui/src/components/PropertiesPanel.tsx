// The inspector (like WE's right-hand "Properties" column) for the selected
// wallpaper, in tabs: Apply (where it shows), Customize (one control per
// property whose `condition` holds, Reset) and About (Unsubscribe).
// Changes are saved (debounced) and the backend restarts the running
// wallpaper with them.
import { useEffect, useMemo, useRef, useState } from "react";
import type { PropertiesView, Wallpaper } from "../api/schemas";
import { api, fileUrl } from "../api/tauri";
import { evalCondition, sameValue } from "../lib/properties";
import { placementKey, placementsOf, removable, resolveTarget, shownAt, targetName, targets } from "../lib/roles";
import { type PanelTab, useLibrary } from "../store/library";
import { useRoles } from "../store/roles";
import { useSettings } from "../store/settings";
import { errorText, toast } from "../store/toast";
import { Button, ConfirmButton, kindName } from "./common";
import { PropertyControl } from "./PropertyControl";

/// The Apply tab: every place the wallpaper can go (the desktop of every
/// monitor or one, the lock screen, the screensaver), each with what it
/// shows now; Apply puts it on the chosen one, so it never passes through
/// the desktop first. The target is remembered (store/roles).
function ApplyTab({ wallpaper: w }: { wallpaper: Wallpaper }) {
  const { roles, targetKey, setTarget, clear } = useRoles();
  const applyToTarget = useLibrary((s) => s.applyToTarget);
  const wallpapers = useLibrary((s) => s.wallpapers);
  if (!roles) return null;
  const here = placementsOf(w.id, roles);
  const hereKeys = new Set(here.map(placementKey));
  const target = resolveTarget(targetKey, roles);
  const already = hereKeys.has(placementKey(target));
  const titleOf = (id: string) => (id === w.id ? "this one" : wallpapers.find((x) => x.id === id)?.title || id);
  return (
    <div className="flex flex-col gap-2 px-5 pt-4 pb-5">
      <div role="radiogroup" aria-label="Show it on" className="flex flex-col gap-1.5">
        {targets(roles).map((t) => {
          const key = placementKey(t);
          const on = key === placementKey(target);
          const now = shownAt(t, roles);
          return (
            <button
              key={key}
              role="radio"
              aria-checked={on}
              onClick={() => setTarget(key)}
              onDoubleClick={() => void applyToTarget(w)}
              className={`flex min-h-12 cursor-pointer items-center gap-3 rounded-lg border px-3 py-2 text-left ${on ? "border-accent bg-bg" : "border-line hover:border-edge"}`}
            >
              <span aria-hidden="true" className={`grid size-[18px] flex-none place-items-center rounded-full border-2 ${on ? "border-accent" : "border-surface"}`}>
                {on && <span className="size-2 rounded-full bg-accent" />}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-sm font-medium">{targetName(t, roles)}</span>
                <span className="block truncate text-xs text-sub">Now: {now.id ? titleOf(now.id) : now.fallback}</span>
              </span>
            </button>
          );
        })}
      </div>
      <Button className="mt-2 h-11" onClick={() => void applyToTarget(w)} disabled={already}>
        {already ? "Applied" : "Apply"}
      </Button>
      {here.length > 0 && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5">
          <span className="text-xs text-sub">In use on</span>
          {here.map((p) => (
            <span key={placementKey(p)} className="inline-flex items-center gap-1 rounded-md bg-card px-2 py-0.5 text-xs">
              {p.label}
              {removable(p) && (
                <button
                  className="cursor-pointer px-0.5 text-sub hover:text-fg"
                  aria-label={`Stop using it for ${p.label}`}
                  title={`Stop using it for ${p.label}`}
                  onClick={() => void clear(p.role, p.output)}
                >
                  ×
                </button>
              )}
            </span>
          ))}
        </div>
      )}
    </div>
  );
}

/// Saving restarts the engine; one restart per burst of edits.
const SAVE_DELAY_MS = 700;

export function PropertiesPanel({ wallpaper: w }: { wallpaper: Wallpaper }) {
  const unsubscribe = useLibrary((s) => s.unsubscribe);
  const [view, setView] = useState<PropertiesView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [values, setValues] = useState<Record<string, unknown>>({});
  // remount controls after Reset (sliders/inputs are uncontrolled)
  const [generation, setGeneration] = useState(0);
  const saveTimer = useRef<ReturnType<typeof setTimeout>>(undefined);

  useEffect(() => {
    setView(null);
    setError(null);
    let current = true;
    api
      .getProperties(w.id)
      .then((v) => {
        if (!current) return; // another wallpaper was selected meanwhile
        setView(v);
        setValues(Object.fromEntries(v.properties.map((p) => [p.name, p.name in v.saved ? v.saved[p.name] : p.value])));
      })
      .catch((e) => current && setError(errorText(e)));
    return () => {
      current = false;
      clearTimeout(saveTimer.current);
    };
  }, [w.id]);

  /// Only the values that differ from the wallpaper's defaults are saved.
  const changed = (vals: Record<string, unknown>) =>
    Object.fromEntries(
      Object.entries(vals).filter(([k, v]) => {
        const p = view?.properties.find((q) => q.name === k);
        return p && !sameValue(v, p.value);
      }),
    );

  const setValue = (name: string, v: unknown) => {
    const next = { ...values, [name]: v };
    setValues(next);
    clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      api.saveProperties(w.id, changed(next)).catch((e) => toast(`Error: ${errorText(e)}`));
    }, SAVE_DELAY_MS);
  };

  const reset = async () => {
    if (!view) return;
    clearTimeout(saveTimer.current);
    setValues(Object.fromEntries(view.properties.map((p) => [p.name, p.value])));
    setGeneration((g) => g + 1);
    await api.saveProperties(w.id, {}).catch((e) => toast(`Error: ${errorText(e)}`));
  };

  const shown = useMemo(
    () => (view?.properties ?? []).filter((p) => !p.condition || evalCondition(p.condition, values)),
    [view, values],
  );

  const omarchy = useSettings((s) => s.omarchy);
  const [theming, setTheming] = useState(false);
  const themeButton = omarchy && w.preview && (
    <Button
      variant="secondary"
      className="w-full"
      disabled={theming}
      title="Generate an Omarchy theme from this wallpaper's colors and apply it to the desktop"
      onClick={async () => {
        setTheming(true);
        toast("Theming the desktop from the wallpaper…");
        try {
          await api.themeFromWallpaper(w.id);
          toast("Desktop theme updated");
        } catch (e) {
          toast(`Theme: ${errorText(e)}`);
        } finally {
          setTheming(false);
        }
      }}
    >
      {theming ? "Theming…" : "Use its colors as the desktop theme"}
    </Button>
  );

  const tab = useLibrary((s) => s.panelTab);
  const setTab = useLibrary((s) => s.setPanelTab);
  const TABS: [PanelTab, string][] = [
    ["apply", "Apply"],
    ["customize", "Customize"],
    ["about", "About"],
  ];

  return (
    <aside aria-label="Selected wallpaper" className="flex w-[340px] flex-none flex-col overflow-y-auto border-l border-line bg-bar">
      {w.preview && <img src={fileUrl(w.preview)} alt="" className="block aspect-video w-full flex-none bg-card object-cover" />}
      <div className="px-5 pt-4">
        <h2 className="m-0 text-base leading-snug font-semibold [overflow-wrap:anywhere]">{w.title || w.id}</h2>
        <div className="mt-1 text-[0.8rem] text-sub">
          {kindName(w.kind)} · {w.workshop ? "Steam Workshop" : "Local folder"}
        </div>
      </div>
      <div role="tablist" aria-label="Wallpaper" className="mx-5 mt-4 flex gap-1 border-b border-line">
        {TABS.map(([t, label]) => (
          <button
            key={t}
            role="tab"
            aria-selected={tab === t}
            onClick={() => setTab(t)}
            className={`-mb-px h-9 cursor-pointer border-b-2 px-3 text-[0.82rem] font-semibold ${tab === t ? "border-accent text-fg" : "border-transparent text-sub hover:text-fg"}`}
          >
            {label}
          </button>
        ))}
      </div>
      <div role="tabpanel">
        {tab === "apply" && (
          <>
            <ApplyTab wallpaper={w} />
            {themeButton && <div className="px-5 pb-5">{themeButton}</div>}
          </>
        )}
        {tab === "customize" && (
          <div className="px-5 pt-4 pb-5" key={generation}>
            {error ? (
              <div className="text-sm text-sub">{error}</div>
            ) : !view ? null : shown.length === 0 ? (
              <div className="text-sm text-sub">No customizable properties.</div>
            ) : (
              <>
                {shown.map((p) => (
                  <PropertyControl
                    key={p.name}
                    p={p}
                    value={values[p.name]}
                    set={(v) => setValue(p.name, v)}
                    wallpaperId={w.id}
                  />
                ))}
                <Button variant="secondary" className="mt-3" onClick={reset}>
                  Reset to defaults
                </Button>
              </>
            )}
          </div>
        )}
        {tab === "about" && (
          <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-4 gap-y-2.5 px-5 pt-4 pb-5 text-sm">
            <dt className="text-sub">Type</dt>
            <dd className="m-0 text-right">{kindName(w.kind)}</dd>
            <dt className="text-sub">Source</dt>
            <dd className="m-0 text-right">{w.workshop ? "Steam Workshop" : "Local folder"}</dd>
            <dt className="text-sub">ID</dt>
            <dd className="m-0 text-right tabular-nums [overflow-wrap:anywhere]">{w.id}</dd>
            {w.workshop && (
              <dd className="col-span-2 m-0 mt-2">
                <ConfirmButton label="Unsubscribe" busyLabel="Unsubscribing…" onConfirm={() => unsubscribe(w)} />
              </dd>
            )}
          </dl>
        )}
      </div>
    </aside>
  );
}
