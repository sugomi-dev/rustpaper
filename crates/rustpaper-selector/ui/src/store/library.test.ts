import { describe, expect, it, vi } from "vitest";
import type { Wallpaper } from "../api/schemas";

vi.mock("../api/tauri", () => ({ api: {} }));

import { visibleWallpapers } from "./library";

const w = (id: string, title: string, kind: Wallpaper["kind"]): Wallpaper => ({
  id,
  title,
  kind,
  preview: null,
  workshop: true,
  added: 0,
});

const wallpapers = [w("1", "Rainy Day", "web"), w("2", "Sunset", "scene"), w("3", "Aeolian", "video"), w("4", "Rain", "scene")];
const shown = (search: string, filter: Parameters<typeof visibleWallpapers>[0]["filter"], used = new Set<string>()) =>
  visibleWallpapers({ wallpapers, search, sort: "title", subTimes: null, filter }, used).map((x) => x.id);

describe("library filters", () => {
  it("narrows by kind, and by search on top", () => {
    expect(shown("", "all")).toEqual(["1", "2", "3", "4"]);
    expect(shown("", "scene")).toEqual(["2", "4"]);
    expect(shown("rain", "scene")).toEqual(["4"]);
    expect(shown("rain", "all")).toEqual(["1", "4"]);
  });

  it("shows the wallpapers in use", () => {
    expect(shown("", "used", new Set(["3", "1"]))).toEqual(["1", "3"]);
    expect(shown("", "used")).toEqual([]);
  });
});
