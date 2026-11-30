// The Library: wallpapers found in the Workshop folders, the selected one
// (whose properties the panel shows), search and ordering.
import { create } from "zustand";
import type { Wallpaper } from "../api/schemas";
import { api } from "../api/tauri";
import { resolveTarget } from "../lib/roles";
import { useRoles } from "./roles";
import { errorText, toast } from "./toast";

export type SortMode = "title" | "subscribed";
/// The chips above the grid: a kind, or the wallpapers in use somewhere.
export type KindFilter = "all" | "scene" | "video" | "web" | "used";
/// The inspector's tabs.
export type PanelTab = "apply" | "customize" | "about";

const SORT_KEY = "rp-lib-sort";
function savedSort(): SortMode {
  try {
    return localStorage.getItem(SORT_KEY) === "subscribed" ? "subscribed" : "title";
  } catch {
    return "title";
  }
}

interface LibraryState {
  wallpapers: Wallpaper[];
  loading: boolean;
  error: string | null;
  selectedId: string | null;
  search: string;
  sort: SortMode;
  filter: KindFilter;
  /// kept while switching wallpapers: customizing several in a row stays
  /// on Customize
  panelTab: PanelTab;
  /// Steam subscription times (unix s) once fetched for the "subscribed" order
  subTimes: Record<string, number> | null;
  load: () => Promise<void>;
  /// Re-scan after the store downloaded or removed something.
  reload: () => Promise<void>;
  select: (id: string | null) => void;
  /// Puts `w` on the desktop of every monitor (the Workshop's Apply).
  apply: (w: Wallpaper) => Promise<void>;
  /// Puts `w` where the panel's "Apply to" says (store/roles targetKey).
  applyToTarget: (w: Wallpaper) => Promise<void>;
  setSearch: (q: string) => void;
  setSort: (s: SortMode) => Promise<void>;
  setFilter: (f: KindFilter) => void;
  setPanelTab: (t: PanelTab) => void;
  unsubscribe: (w: Wallpaper) => Promise<boolean>;
}

/// Steam keeps no subscription time on disk: the times come from the
/// Workshop helper (Steam running); without it the folder's creation time
/// (the download) stands in.
async function fetchSubTimes(): Promise<Record<string, number>> {
  try {
    return await api.workshopSubscriptions();
  } catch {
    toast("Steam unavailable: sorting by download date");
    return {};
  }
}

export const useLibrary = create<LibraryState>((set, get) => ({
  wallpapers: [],
  loading: true,
  error: null,
  selectedId: null,
  search: "",
  sort: savedSort(),
  filter: "all",
  panelTab: "apply",
  subTimes: null,
  load: async () => {
    try {
      const wallpapers = await api.listWallpapers();
      const subTimes = get().sort === "subscribed" ? await fetchSubTimes() : null;
      set({ wallpapers, subTimes, loading: false, error: null });
    } catch (e) {
      set({ loading: false, error: errorText(e) });
    }
  },
  reload: async () => {
    const wallpapers = await api.listWallpapers();
    const { selectedId, sort } = get();
    const subTimes = sort === "subscribed" ? await fetchSubTimes() : get().subTimes;
    set({
      wallpapers,
      subTimes,
      selectedId: wallpapers.some((w) => w.id === selectedId) ? selectedId : null,
    });
  },
  select: (id) => set({ selectedId: id }),
  apply: async (w) => {
    try {
      await api.apply(w.id);
      toast(`Applied: ${w.title || w.id}`);
      set({ selectedId: w.id });
    } catch (e) {
      toast(`Error: ${errorText(e)}`);
    }
    // the badges show where each wallpaper is
    await useRoles.getState().load();
  },
  applyToTarget: async (w) => {
    const { roles, targetKey, assign } = useRoles.getState();
    if (!roles) return get().apply(w);
    const t = resolveTarget(targetKey, roles);
    set({ selectedId: w.id });
    await assign(w.id, w.title, t.role, t.output);
  },
  setSearch: (search) => set({ search }),
  setFilter: (filter) => set({ filter }),
  setPanelTab: (panelTab) => set({ panelTab }),
  setSort: async (sort) => {
    try {
      localStorage.setItem(SORT_KEY, sort);
    } catch {
      /* per-viewer convenience only */
    }
    set({ sort });
    if (sort === "subscribed" && !get().subTimes) set({ subTimes: await fetchSubTimes() });
  },
  unsubscribe: async (w) => {
    try {
      await api.workshopUnsubscribe(w.id);
      toast(`Unsubscribed: ${w.title || w.id}`);
      await get().reload();
      return true;
    } catch (e) {
      toast(errorText(e));
      return false;
    }
  },
}));

/// The wallpaper matches the search box.
export function matchesSearch(w: Wallpaper, search: string): boolean {
  const q = search.trim().toLowerCase();
  return !q || w.title.toLowerCase().includes(q) || w.id.includes(q);
}

/// The wallpaper matches a chip; `used`: the ids in use somewhere.
export function matchesFilter(w: Wallpaper, filter: KindFilter, used: ReadonlySet<string>): boolean {
  if (filter === "all") return true;
  if (filter === "used") return used.has(w.id);
  return w.kind === filter;
}

/// Search + chip + order, as shown in the grid.
export function visibleWallpapers(
  s: Pick<LibraryState, "wallpapers" | "search" | "sort" | "subTimes"> & { filter?: KindFilter },
  used: ReadonlySet<string> = new Set(),
): Wallpaper[] {
  const filter = s.filter ?? "all";
  const shown = s.wallpapers.filter((w) => matchesSearch(w, s.search) && matchesFilter(w, filter, used));
  if (s.sort !== "subscribed") return shown; // backend sends title order
  // Steam's subscriptions first (by subscription time), then folders without
  // an active subscription (old installs) by download date
  const sub = (w: Wallpaper) => s.subTimes?.[w.id] ?? 0;
  return [...shown].sort(
    (a, b) => Number(sub(b) > 0) - Number(sub(a) > 0) || sub(b) - sub(a) || b.added - a.added,
  );
}
