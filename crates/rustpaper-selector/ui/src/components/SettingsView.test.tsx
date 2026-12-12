// @vitest-environment jsdom
// The Wallpaper Engine section's clicks: each control calls its command
// and reflects what the backend says (the commands are mocked).
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PerformanceView } from "../api/schemas";

const api = vi.hoisted(() => ({
  setupSteam: vi.fn(),
  getPerformance: vi.fn(),
  setStage: vi.fn(),
  setAudioReactive: vi.fn(),
  setSandbox: vi.fn(),
  setOffline: vi.fn(),
}));
vi.mock("../api/tauri", () => ({ api }));

import { useToast } from "../store/toast";
import { SANDBOX_LIMITS, WallpaperEngineSection } from "./SettingsView";

function view(over: Partial<PerformanceView> = {}): PerformanceView {
  return {
    preset: "high",
    settings: [],
    presets: [],
    values: {},
    playback: {} as PerformanceView["playback"],
    playback_settings: [],
    video_player: "mpv",
    mpv_installed: true,
    wine_wayland: false,
    audio_reactive: false,
    stage: "auto",
    sandbox: true,
    offline: false,
    launch_option: { set: true, current: true, engine: "/usr/bin/rustpaper" },
    ...over,
  };
}

const toggle = (name: string) => screen.getByRole("switch", { name }) as HTMLButtonElement;

beforeEach(() => {
  for (const f of Object.values(api)) f.mockReset().mockResolvedValue(undefined);
});
afterEach(cleanup);

describe("WallpaperEngineSection", () => {
  it("sets up Steam when the launch option is missing", async () => {
    api.getPerformance.mockResolvedValue(view());
    render(<WallpaperEngineSection view={view({ launch_option: { set: false, current: false, engine: null } })} />);
    expect(screen.getByText("Not set")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Set up Steam" }));
    expect(screen.getByRole("button", { name: "Setting up…" })).toBeTruthy();
    await waitFor(() => expect(screen.getByText("Set")).toBeTruthy());
    expect(api.setupSteam).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", { name: "Set up Steam" })).toBeNull();
  });

  it("offers setting it up again when another build wrote it", () => {
    render(
      <WallpaperEngineSection view={view({ launch_option: { set: true, current: false, engine: "/tmp/old" } })} />,
    );
    expect(toggle("Audio-reactive wallpapers").disabled).toBe(true);
    expect(screen.getByText("Outdated")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Set up Steam" })).toBeTruthy();
  });

  it("says when setting it up failed", async () => {
    api.setupSteam.mockRejectedValue("Steam is not installed");
    render(<WallpaperEngineSection view={view({ launch_option: { set: false, current: false, engine: null } })} />);
    fireEvent.click(screen.getByRole("button", { name: "Set up Steam" }));
    await waitFor(() => expect(useToast.getState().message).toBe("Error: Steam is not installed"));
    expect(screen.getByRole("button", { name: "Set up Steam" })).toBeTruthy();
  });

  it("changes the stage, private only with the launch option", () => {
    render(<WallpaperEngineSection view={view()} />);
    const select = screen.getByRole("combobox") as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "desktop" } });
    expect(api.setStage).toHaveBeenCalledWith("desktop");
    expect(select.value).toBe("desktop");
    cleanup();
    render(<WallpaperEngineSection view={view({ launch_option: { set: false, current: false, engine: null } })} />);
    const private_ = screen.getByRole("option", { name: "Private stage" }) as HTMLOptionElement;
    expect(private_.disabled).toBe(true);
  });

  it("enables output capture separately from volume", () => {
    render(<WallpaperEngineSection view={view()} />);
    fireEvent.click(toggle("Audio-reactive wallpapers"));
    expect(api.setAudioReactive).toHaveBeenCalledWith(true);
  });

  it("toggles the sandbox and the network", () => {
    render(<WallpaperEngineSection view={view()} />);
    fireEvent.click(toggle("Cut the network"));
    expect(api.setOffline).toHaveBeenCalledWith(true);
    expect(screen.getByText("Cut")).toBeTruthy();
    fireEvent.click(toggle("Sandbox"));
    expect(api.setSandbox).toHaveBeenCalledWith(false);
    // the network switch needs the sandbox
    expect(toggle("Cut the network").disabled).toBe(true);
  });

  it("says what the sandbox does not hide", () => {
    render(<WallpaperEngineSection view={view()} />);
    expect(screen.getByText((t) => t.includes(SANDBOX_LIMITS))).toBeTruthy();
  });

  it("needs the launch option for the sandbox", () => {
    render(<WallpaperEngineSection view={view({ launch_option: { set: false, current: false, engine: null } })} />);
    expect(toggle("Sandbox").disabled).toBe(true);
    expect(toggle("Cut the network").disabled).toBe(true);
  });
});
