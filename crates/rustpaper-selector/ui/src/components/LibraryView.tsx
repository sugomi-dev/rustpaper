// The Library: the wallpapers found in the Workshop folders and the
// inspector of the selected one. One click selects a wallpaper (its
// preview, where it can show, its properties); nothing changes on screen
// until it is applied, so a lock screen or screensaver wallpaper never
// passes through the desktop. A double click applies it to the chosen
// target.
import { useEffect, useMemo, useRef } from "react";
import { fileUrl } from "../api/tauri";
import { placementsOf } from "../lib/roles";
import { type KindFilter, type SortMode, matchesFilter, matchesSearch, useLibrary, visibleWallpapers } from "../store/library";
import { useRoles } from "../store/roles";
import { PageHeader, Thumb, field, kindName } from "./common";
import { PropertiesPanel } from "./PropertiesPanel";

const CHIPS: [KindFilter, string][] = [
  ["all", "All"],
  ["scene", "Scenes"],
  ["video", "Videos"],
  ["web", "Web"],
  ["used", "In use"],
];

export function LibraryView() {
  const lib = useLibrary();
  const { wallpapers, search, sort, filter, subTimes, selectedId, loading, error, select, applyToTarget } = lib;
  const roles = useRoles((s) => s.roles);
  const used = useMemo(
    () => new Set(roles ? wallpapers.filter((w) => placementsOf(w.id, roles).length > 0).map((w) => w.id) : []),
    [wallpapers, roles],
  );
  const shown = useMemo(
    () => visibleWallpapers({ wallpapers, search, sort, subTimes, filter }, used),
    [wallpapers, search, sort, subTimes, filter, used],
  );
  const counts = useMemo(() => {
    const found = wallpapers.filter((w) => matchesSearch(w, search));
    return Object.fromEntries(CHIPS.map(([f]) => [f, found.filter((w) => matchesFilter(w, f, used)).length]));
  }, [wallpapers, search, used]);
  const selected = wallpapers.find((w) => w.id === selectedId) ?? null;

  // "/" jumps to the search box, as in most galleries
  const searchBox = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement;
      if (e.key === "/" && !typing) {
        e.preventDefault();
        searchBox.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <>
      <div className="flex min-w-0 flex-1 flex-col">
        <PageHeader title="Library">
          {/* one group that shrinks (the search box first) instead of wrapping */}
          <div className="flex min-w-0 flex-[999_1_0] justify-end gap-2">
            <label className="flex h-9 min-w-28 flex-[0_1_240px] items-center gap-2 rounded-lg border border-line bg-bar px-2.5 focus-within:border-accent">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true" className="flex-none text-sub">
                <circle cx="11" cy="11" r="7" />
                <path d="M20 20l-3.5-3.5" />
              </svg>
              <span className="sr-only">Search the library</span>
              <input
                ref={searchBox}
                type="search"
                className="min-w-0 flex-1 bg-transparent text-sm text-fg outline-none"
                placeholder="Search"
                value={search}
                onChange={(e) => lib.setSearch(e.currentTarget.value)}
              />
              <kbd className="rounded border border-edge px-1.5 font-sans text-[0.68rem] text-sub">/</kbd>
            </label>
            <label>
              <span className="sr-only">Order</span>
              <select
                className={field}
                title="Order: by title, or the most recently subscribed first"
                value={sort}
                onChange={(e) => void lib.setSort(e.currentTarget.value as SortMode)}
              >
                <option value="title">A–Z</option>
                <option value="subscribed">Newest</option>
              </select>
            </label>
          </div>
        </PageHeader>
        <div className="flex flex-wrap gap-1.5 border-b border-line px-6 pb-4">
          {CHIPS.map(([f, label]) => (
            <button
              key={f}
              aria-pressed={filter === f}
              onClick={() => lib.setFilter(f)}
              className={`h-8 cursor-pointer rounded-lg px-3 text-sm font-medium ${filter === f ? "bg-card text-fg" : "text-sub hover:text-fg"}`}
            >
              {label} <span className="font-normal text-sub tabular-nums">{counts[f]}</span>
            </button>
          ))}
        </div>
        <div className="flex-1 overflow-y-auto">
          {loading && <div className="p-6 text-sub">Loading wallpapers…</div>}
          {error && <div className="p-6 text-sub">Failed to load: {error}</div>}
          {!loading && !error && shown.length === 0 && (
            <div className="p-6 text-sub">{filter === "used" ? "No wallpaper is in use yet." : "No wallpaper matches."}</div>
          )}
          <div className="grid grid-cols-[repeat(auto-fill,minmax(200px,1fr))] gap-x-4 gap-y-5 px-6 pt-5 pb-8">
            {shown.map((w) => (
              <button
                key={w.id}
                onClick={() => select(w.id)}
                onDoubleClick={() => void applyToTarget(w)}
                title="Click to select, double-click to apply"
                className="group flex cursor-pointer flex-col gap-2 text-left"
              >
                <div
                  className={`relative overflow-hidden rounded-xl ring-offset-2 ring-offset-bg transition ${w.id === selectedId ? "ring-2 ring-accent" : "group-hover:ring-2 group-hover:ring-edge"}`}
                >
                  <Thumb src={w.preview ? fileUrl(w.preview) : null} />
                  {roles && (
                    <span className="absolute bottom-2 left-2 flex flex-wrap gap-1">
                      {placementsOf(w.id, roles).map((p) => (
                        <span key={p.label} className="rounded-md bg-black/75 px-1.5 py-0.5 text-[0.68rem] font-semibold text-white">
                          {p.label}
                        </span>
                      ))}
                    </span>
                  )}
                </div>
                <div className="flex items-baseline gap-2 px-0.5">
                  <span className="min-w-0 flex-1 truncate text-sm font-medium" title={w.title}>
                    {w.title || w.id}
                  </span>
                  <span className="text-xs text-sub">{kindName(w.kind)}</span>
                </div>
              </button>
            ))}
          </div>
        </div>
      </div>
      {selected && <PropertiesPanel key={selected.id} wallpaper={selected} />}
    </>
  );
}
