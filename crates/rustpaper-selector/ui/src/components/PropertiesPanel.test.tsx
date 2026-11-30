// @vitest-environment jsdom
// The inspector's tabs: Apply lists every target with what it shows now and
// applies to the chosen one; Customize shows the properties; About offers
// Unsubscribe for Workshop items (the commands are mocked).
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RolesView, Wallpaper } from "../api/schemas";

const api = vi.hoisted(() => ({
  getProperties: vi.fn(),
  saveProperties: vi.fn(),
  apply: vi.fn(),
  getRoles: vi.fn(),
}));
vi.mock("../api/tauri", () => ({ api, fileUrl: (p: string) => p }));

import { useLibrary } from "../store/library";
import { useRoles } from "../store/roles";
import { PropertiesPanel } from "./PropertiesPanel";

const wallpaper = (id: string, title: string): Wallpaper => ({ id, title, kind: "scene", preview: null, workshop: true, added: 0 });
const rain = wallpaper("1", "Rainy Day");
const sunset = wallpaper("2", "Sunset");

const roles: RolesView = {
  outputs: [
    { name: "HDMI-A-1", width: 3840, height: 2160 },
    { name: "DP-1", width: 1920, height: 1080 },
  ],
  desktop: "2",
  monitors: {},
  lock: "1",
  screensaver: { enabled: false, seconds: 150, all: null, monitors: {} },
};

beforeEach(() => {
  for (const f of Object.values(api)) f.mockReset().mockResolvedValue(undefined);
  api.getRoles.mockResolvedValue(roles);
  api.getProperties.mockResolvedValue({
    properties: [{ name: "speed", type: "slider", text: "Rain speed", value: 5, min: 0, max: 10 }],
    saved: {},
  });
  useRoles.setState({ roles, targetKey: null });
  useLibrary.setState({ wallpapers: [rain, sunset], panelTab: "apply", selectedId: "1" });
});
afterEach(cleanup);

describe("PropertiesPanel", () => {
  it("lists the targets with what each shows", () => {
    render(<PropertiesPanel wallpaper={rain} />);
    const options = screen.getAllByRole("radio");
    expect(options.map((o) => o.textContent)).toEqual([
      "Desktop · every screenNow: Sunset",
      "Desktop · HDMI-A-1Now: same as every screen",
      "Desktop · DP-1Now: same as every screen",
      "Lock screenNow: this one",
      "Screensaver · every screenNow: same as the desktop",
      "Screensaver · HDMI-A-1Now: same as the screensaver for every screen",
      "Screensaver · DP-1Now: same as the screensaver for every screen",
    ]);
  });

  it("applies to the chosen target, and says where it already is", async () => {
    render(<PropertiesPanel wallpaper={rain} />);
    fireEvent.click(screen.getByRole("radio", { name: /Lock screen/ }));
    expect(screen.getByRole("button", { name: "Applied" })).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("radio", { name: /Desktop · DP-1/ }));
    fireEvent.click(screen.getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(api.apply).toHaveBeenCalledWith("1", "desktop", "DP-1"));
  });

  it("shows the properties on Customize and Unsubscribe on About", async () => {
    render(<PropertiesPanel wallpaper={rain} />);
    fireEvent.click(screen.getByRole("tab", { name: "Customize" }));
    await waitFor(() => expect(screen.getByText("Rain speed")).toBeTruthy());
    expect(screen.getByRole("button", { name: "Reset to defaults" })).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "About" }));
    expect(screen.getByRole("button", { name: "Unsubscribe" })).toBeTruthy();
    expect(useLibrary.getState().panelTab).toBe("about");
  });
});
