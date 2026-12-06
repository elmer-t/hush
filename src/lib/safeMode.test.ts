import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const setSafeMode = vi.fn<(on: boolean) => Promise<boolean>>();
const safeMode = vi.fn<() => Promise<boolean>>();
vi.mock("$lib/api", () => ({ api: { safeMode: () => safeMode(), setSafeMode: (on: boolean) => setSafeMode(on) } }));

import { returnsToSecurity, switchSafeMode } from "$lib/safeMode";

let stored: Map<string, string>;

beforeEach(() => {
  stored = new Map();
  vi.stubGlobal("sessionStorage", {
    getItem: (k: string) => stored.get(k) ?? null,
    setItem: (k: string, v: string) => void stored.set(k, v),
    removeItem: (k: string) => void stored.delete(k),
  });
  setSafeMode.mockReset();
  // On before each switch, unless the test says otherwise.
  safeMode.mockReset().mockResolvedValue(true);
});

afterEach(() => vi.unstubAllGlobals());

describe("switchSafeMode", () => {
  it("saves pending edits before it asks the app, which reloads the page", async () => {
    const order: string[] = [];
    setSafeMode.mockImplementation(async () => (order.push("switch"), false));
    await switchSafeMode(false, async () => void order.push("save"));
    expect(order).toEqual(["save", "switch"]);
  });

  it("does not switch when saving fails", async () => {
    await expect(switchSafeMode(false, () => Promise.reject(new Error("disk full")))).rejects.toThrow("disk full");
    expect(setSafeMode).not.toHaveBeenCalled();
    expect(returnsToSecurity()).toBe(false);
  });

  it("comes back to Settings → Security after the reload, once", async () => {
    setSafeMode.mockResolvedValue(false);
    expect(await switchSafeMode(false, async () => {})).toBe(false);
    // The next page asks.
    expect(returnsToSecurity()).toBe(true);
    expect(returnsToSecurity()).toBe(false);
  });

  it("has the wish stored before the app is asked: the reload can come before the answer", async () => {
    let during: string | null = null;
    setSafeMode.mockImplementation(async () => ((during = [...stored.values()].join()), true));
    await switchSafeMode(true, async () => {});
    expect(during).toBe("1");
  });

  it("stays where it is when the user says no", async () => {
    setSafeMode.mockResolvedValue(true); // asked to turn off, still on
    expect(await switchSafeMode(false, async () => {})).toBe(true);
    expect(returnsToSecurity()).toBe(false);
  });

  it("stays where it is when safe mode already was what was asked for", async () => {
    setSafeMode.mockResolvedValue(true);
    expect(await switchSafeMode(true, async () => {})).toBe(true);
    expect(returnsToSecurity()).toBe(false);
  });

  it("stays where it is when the app fails", async () => {
    setSafeMode.mockRejectedValue(new Error("could not save app config"));
    await expect(switchSafeMode(true, async () => {})).rejects.toThrow("app config");
    expect(returnsToSecurity()).toBe(false);
  });

  it("works without sessionStorage", async () => {
    vi.stubGlobal("sessionStorage", {
      getItem: () => { throw new Error("denied"); },
      setItem: () => { throw new Error("denied"); },
      removeItem: () => { throw new Error("denied"); },
    });
    setSafeMode.mockResolvedValue(false);
    expect(await switchSafeMode(false, async () => {})).toBe(false);
    expect(returnsToSecurity()).toBe(false);
  });
});
