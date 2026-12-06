import { beforeEach, describe, expect, it, vi } from "vitest";

const setSafeMode = vi.fn<(on: boolean) => Promise<boolean>>();
const safeMode = vi.fn<() => Promise<boolean>>();
vi.mock("$lib/api", () => ({ api: { safeMode: () => safeMode(), setSafeMode: (on: boolean) => setSafeMode(on) } }));

import { onSafeModeChange, switchSafeMode } from "$lib/safeMode";

beforeEach(() => {
  setSafeMode.mockReset();
  // On before each switch, unless the test says otherwise.
  safeMode.mockReset().mockResolvedValue(true);
});

describe("switchSafeMode", () => {
  it("tells the listeners the new state, without loading the page again", async () => {
    const reload = vi.fn();
    vi.stubGlobal("location", { reload });
    const heard: boolean[] = [];
    const stop = onSafeModeChange((on) => heard.push(on));
    setSafeMode.mockResolvedValue(false);
    expect(await switchSafeMode(false)).toBe(false);
    safeMode.mockResolvedValue(false);
    setSafeMode.mockResolvedValue(true);
    expect(await switchSafeMode(true)).toBe(true);
    expect(heard).toEqual([false, true]);
    expect(reload).not.toHaveBeenCalled();
    stop();
    vi.unstubAllGlobals();
  });

  it("tells nobody when the user says no", async () => {
    const heard: boolean[] = [];
    const stop = onSafeModeChange((on) => heard.push(on));
    setSafeMode.mockResolvedValue(true); // asked to turn off, still on
    expect(await switchSafeMode(false)).toBe(true);
    expect(heard).toEqual([]);
    stop();
  });

  it("tells nobody when safe mode already was what was asked for", async () => {
    const heard: boolean[] = [];
    const stop = onSafeModeChange((on) => heard.push(on));
    setSafeMode.mockResolvedValue(true);
    expect(await switchSafeMode(true)).toBe(true);
    expect(heard).toEqual([]);
    stop();
  });

  it("tells nobody when the app fails", async () => {
    const heard: boolean[] = [];
    const stop = onSafeModeChange((on) => heard.push(on));
    setSafeMode.mockRejectedValue(new Error("could not save app config"));
    await expect(switchSafeMode(true)).rejects.toThrow("app config");
    expect(heard).toEqual([]);
    stop();
  });

  it("stops telling a listener that unsubscribed", async () => {
    const heard: boolean[] = [];
    onSafeModeChange((on) => heard.push(on))();
    setSafeMode.mockResolvedValue(false);
    await switchSafeMode(false);
    expect(heard).toEqual([]);
  });
});
