// Shapes of what the Rust commands return (src/main.rs, src/workshop.rs and
// crates/rustpaper-workshop/src/protocol.rs), checked at the boundary so a
// backend change surfaces as one clear error instead of undefined fields
// deep in the UI.
import { z } from "zod";

export const WallpaperKind = z.enum(["scene", "video", "web", "unknown"]);
export type WallpaperKind = z.infer<typeof WallpaperKind>;

/// list_wallpapers -> WallpaperEntry (main.rs)
export const Wallpaper = z.object({
  id: z.string(),
  title: z.string(),
  kind: WallpaperKind,
  preview: z.string().nullable(),
  workshop: z.boolean(),
  added: z.number(),
});
export type Wallpaper = z.infer<typeof Wallpaper>;
export const Wallpapers = z.array(Wallpaper);

/// get_settings -> SettingsView (main.rs); autostart = the engine's systemd
/// service is enabled
export const Settings = z.object({
  last_id: z.string().nullable(),
  autostart: z.boolean(),
  volume: z.number().int().min(0).max(100),
  wallpaper_theme: z.boolean().default(false),
  /// the desktop's lock triggers run Rustpaper's animated lock screen
  animated_lock: z.boolean().default(false),
});
export type Settings = z.infer<typeof Settings>;

/// set_animated_lock -> what the engine says to tell the user
export const Note = z.string();

/// Where a wallpaper shows (rustpaper-core state.rs Role).
export const Role = z.enum(["desktop", "lock", "screensaver"]);
export type Role = z.infer<typeof Role>;

/// get_roles -> RolesView (main.rs): the monitors (`rustpaper outputs`) and
/// the wallpaper chosen for each role (ids; per monitor by output name).
export const RolesView = z.object({
  outputs: z.array(z.object({ name: z.string(), width: z.number(), height: z.number() })),
  desktop: z.string().nullable(),
  monitors: z.record(z.string(), z.string()),
  lock: z.string().nullable(),
  screensaver: z.object({
    enabled: z.boolean(),
    seconds: z.number(),
    all: z.string().nullable(),
    monitors: z.record(z.string(), z.string()),
  }),
});
export type RolesView = z.infer<typeof RolesView>;

/// One `general.properties` entry of project.json, as written by Workshop
/// authors: loosely typed on purpose (values are numbers, strings or bools
/// depending on the property and the author).
export const PropertyValue = z.union([z.string(), z.number(), z.boolean(), z.null()]);
export type PropertyValue = z.infer<typeof PropertyValue>;

export const Property = z
  .object({
    name: z.string(),
    type: z.string().optional(),
    text: z.string().nullish(),
    value: z.unknown().optional(),
    order: z.number().optional(),
    condition: z.string().optional(),
    min: z.coerce.number().optional(),
    max: z.coerce.number().optional(),
    step: z.coerce.number().optional(),
    precision: z.coerce.number().optional(),
    fraction: z.boolean().optional(),
    options: z
      .array(z.object({ label: z.unknown().optional(), value: z.unknown() }).passthrough())
      .optional(),
  })
  .passthrough();
export type Property = z.infer<typeof Property>;

/// get_properties -> PropertiesView
export const PropertiesView = z.object({
  properties: z.array(Property),
  saved: z.record(z.unknown()),
  applied: z.boolean(),
});
export type PropertiesView = z.infer<typeof PropertiesView>;

// ---- Performance tab (main.rs PerformanceView, rustpaper-core performance) --

export const SettingValue = z.union([z.string(), z.number(), z.boolean()]);
export type SettingValue = z.infer<typeof SettingValue>;

const SettingBase = { key: z.string(), label: z.string(), default: SettingValue, hint: z.string() };
export const QualitySetting = z.discriminatedUnion("kind", [
  z.object({ ...SettingBase, kind: z.literal("select"), options: z.array(z.tuple([z.string(), z.string()])) }),
  z.object({ ...SettingBase, kind: z.literal("slider"), min: z.number(), max: z.number(), step: z.number() }),
  z.object({ ...SettingBase, kind: z.literal("toggle") }),
]);
export type QualitySetting = z.infer<typeof QualitySetting>;

export const PlaybackAction = z.enum(["run", "pause"]);
export type PlaybackAction = z.infer<typeof PlaybackAction>;
export const Playback = z.object({
  fullscreen: PlaybackAction,
  maximized: PlaybackAction,
  focused: PlaybackAction,
  sleep: PlaybackAction,
  battery: PlaybackAction,
});
export type Playback = z.infer<typeof Playback>;

export const VideoPlayer = z.enum(["mpv", "we"]);
export type VideoPlayer = z.infer<typeof VideoPlayer>;

export const StageChoice = z.enum(["auto", "desktop", "private"]);
export type StageChoice = z.infer<typeof StageChoice>;

/// WE's Steam launch option (`rustpaper setup-steam`).
export const LaunchOption = z.object({
  set: z.boolean(),
  /// it runs this selector's engine
  current: z.boolean(),
  engine: z.string().nullable(),
});
export type LaunchOption = z.infer<typeof LaunchOption>;

export const PerformanceView = z.object({
  settings: z.array(QualitySetting),
  values: z.record(SettingValue),
  presets: z.array(z.object({ name: z.string(), values: z.record(SettingValue) })),
  preset: z.string(),
  playback: Playback,
  playback_settings: z.array(z.object({ key: Playback.keyof(), label: z.string(), hint: z.string() })),
  // older backends: Wallpaper Engine plays videos
  video_player: VideoPlayer.catch("we"),
  mpv_installed: z.boolean().catch(false),
  // older backends: Wine's X11 driver
  audio_reactive: z.boolean().catch(false),
  wine_wayland: z.boolean().catch(false),
  // older backends: no stage choice, no sandbox, launch option unknown
  stage: StageChoice.catch("auto"),
  sandbox: z.boolean().catch(false),
  offline: z.boolean().catch(false),
  launch_option: LaunchOption.catch({ set: false, current: false, engine: null }),
});
export type PerformanceView = z.infer<typeof PerformanceView>;

export const Colors = z.array(z.string().regex(/^#[0-9a-f]{6}$/i));

// ---- Workshop (rustpaper-workshop protocol.rs) ----------------------------

export const ItemState = z.object({
  subscribed: z.boolean(),
  installed: z.boolean(),
  downloading: z.boolean(),
  needs_update: z.boolean(),
  downloaded: z.number(),
  total: z.number(),
});
export type ItemState = z.infer<typeof ItemState>;

export const WorkshopItem = z.object({
  id: z.string(),
  title: z.string(),
  preview_url: z.string(),
  kind: z.enum(["scene", "video", "web"]),
  rating: z.enum(["everyone", "questionable", "mature"]),
  tags: z.array(z.string()),
  subscriptions: z.number(),
  votes_up: z.number(),
  votes_down: z.number(),
  file_size: z.number(),
  time_updated: z.number(),
  state: ItemState,
});
export type WorkshopItem = z.infer<typeof WorkshopItem>;

export const WorkshopPage = z.object({
  total: z.number(),
  page: z.number(),
  items: z.array(WorkshopItem),
});
export type WorkshopPage = z.infer<typeof WorkshopPage>;

/// get_theme / `theme-changed` -> omarchy::Theme (null outside Omarchy)
export const Theme = z.object({
  name: z.string(),
  mode: z.enum(["dark", "light"]),
  colors: z.record(z.string()),
});
export type Theme = z.infer<typeof Theme>;
export const MaybeTheme = Theme.nullable();

/// desktop_info
export const DesktopInfo = z.object({
  hyprland: z.boolean(),
  omarchy: z.boolean(),
  start_tab: z.enum(["library", "store", "performance", "settings"]).nullable().catch(null),
});
export type DesktopInfo = z.infer<typeof DesktopInfo>;

/// engine_status -> an engine shows the wallpapers (the service, or the
/// selector's own child)
export const EngineStatus = z.boolean();

export const StatusMap = z.record(ItemState);
export const Subscriptions = z.record(z.number());

export const WorkshopSort = z.enum(["trend", "top", "subscriptions", "recent", "updated", "subscribed"]);
export type WorkshopSort = z.infer<typeof WorkshopSort>;
export const WorkshopKind = z.enum(["all", "scene", "video", "web"]);
export type WorkshopKind = z.infer<typeof WorkshopKind>;

export interface WorkshopQuery {
  sort: WorkshopSort;
  kind: WorkshopKind;
  search: string;
  mature: boolean;
  page: number;
}
