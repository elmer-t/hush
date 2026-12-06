import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ThemeState } from "$lib/api";

// The backend: theme files by name, the stored choice, and what was asked of it.
let files: Record<string, string>;
let state: ThemeState;
const kept: (string | null)[] = [];
vi.mock("$lib/api", () => ({
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
  api: {
    themeState: async () => state,
    readTheme: async (name: string) => {
      if (state.safeMode) throw new Error("safe mode is on");
      if (!(name in files)) throw new Error(`the theme “${name}” is not in the themes folder`);
      return files[name];
    },
    keepTheme: async (name: string | null) => {
      kept.push(name);
      state = { ...state, chosen: name, paused: false };
    },
  },
}));
const themeChanged = vi.fn();
vi.mock("$lib/theme", () => ({ themeChanged: () => themeChanged() }));

const { KEEP_SECONDS, STYLE_ID, chooseNoTheme, keepTheme, remoteHosts, revertTheme, startUserTheme, stopUserTheme, tryTheme, userTheme } = await import(
  "$lib/userTheme.svelte"
);

// The least of a document the module needs: <head> with children that have an id and text.
type FakeStyle = { id: string; textContent: string; remove: () => void };
let head: FakeStyle[];
const style = () => head.find((el) => el.id === STYLE_ID);

beforeEach(() => {
  vi.useFakeTimers();
  head = [{ id: "app", textContent: "", remove: () => {} }];
  vi.stubGlobal("document", {
    getElementById: (id: string) => head.find((el) => el.id === id) ?? null,
    createElement: () => {
      const el: FakeStyle = { id: "", textContent: "", remove: () => void head.splice(head.indexOf(el), 1) };
      return el;
    },
    head: { append: (el: FakeStyle) => void head.push(el) },
  });
  files = { "night.css": ":root { --bg: black; }", "day.css": ":root { --bg: white; }" };
  state = { safeMode: false, themes: ["day.css", "night.css"], chosen: null, paused: false, folder: "/config/themes" };
  kept.length = 0;
  themeChanged.mockClear();
  stopUserTheme();
  themeChanged.mockClear();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("remoteHosts", () => {
  it.each([
    ["@import url(https://fonts.example/a.css);", ["fonts.example"]],
    ['@import "//cdn.example/a.css";', ["cdn.example"]],
    [".a { background: url('http://img.example:8080/p.png') }", ["img.example:8080"]],
    ['@font-face { src: url("https://b.example/f.woff2"), url(https://a.example/f.woff) }', ["a.example", "b.example"]],
    [".a { background: image-set('https://set.example/p.png' 1x) }", ["set.example"]],
    [".a{background:url(HTTPS://Up.Example/p.png)} .b{background:url(https://up.example/q.png)}", ["up.example"]],
  ])("finds the hosts in %s", (css, hosts) => {
    expect(remoteHosts(css)).toEqual(hosts);
  });

  it.each([
    ":root { --bg: #000; }",
    ".a { background: url(data:image/png;base64,AAAA//BBBB) }",
    ".a { background: url(#x); mask: url('img/local.png') }",
    "/* from https://example.com/theme */ .a { color: red }",
    '@font-face { font-family: x; src: url("data:font/woff2;base64,d09GMgABAAAAA//8=") }',
  ])("finds none in %s", (css) => {
    expect(remoteHosts(css)).toEqual([]);
  });
});

describe("after unlock", () => {
  it("applies the kept theme, last in <head>, and tells the app the tokens changed", async () => {
    state.chosen = "night.css";
    await startUserTheme();
    expect(head.at(-1)).toMatchObject({ id: STYLE_ID, textContent: files["night.css"] });
    expect(userTheme.applied).toBe("night.css");
    expect(userTheme.trial).toBeNull();
    expect(themeChanged).toHaveBeenCalledTimes(1);
  });

  it("applies nothing while safe mode is on, whatever is stored", async () => {
    state = { ...state, safeMode: true, chosen: "night.css", themes: [] };
    await startUserTheme();
    expect(style()).toBeUndefined();
    expect(userTheme.applied).toBeNull();
    expect(themeChanged).not.toHaveBeenCalled();
  });

  it("does not bring back a paused theme by itself", async () => {
    state = { ...state, chosen: "night.css", paused: true };
    await startUserTheme();
    expect(style()).toBeUndefined();
    expect(kept).toEqual([]);
  });

  it("falls back to no theme, with a notice, when the file is gone", async () => {
    state.chosen = "gone.css";
    await startUserTheme();
    expect(style()).toBeUndefined();
    expect(userTheme.notice).toContain("gone.css");
    expect(kept).toEqual([null]);
  });

  it("applies nothing when there is no theme", async () => {
    await startUserTheme();
    expect(style()).toBeUndefined();
    expect(userTheme.notice).toBe("");
  });
});

describe("trying a theme", () => {
  it("applies it and asks, counting down", async () => {
    await tryTheme("night.css");
    expect(style()?.textContent).toBe(files["night.css"]);
    expect(userTheme.trial).toEqual({ name: "night.css", hosts: [], secondsLeft: KEEP_SECONDS });
    expect(kept).toEqual([]);
    vi.advanceTimersByTime(4000);
    expect(userTheme.trial?.secondsLeft).toBe(KEEP_SECONDS - 4);
  });

  it("names the hosts of a theme that goes online", async () => {
    files["online.css"] = "@import url(https://fonts.example/a.css); .a { background: url(https://img.example/p.png) }";
    await tryTheme("online.css");
    expect(userTheme.trial?.hosts).toEqual(["fonts.example", "img.example"]);
  });

  it("keeps it when the user says so", async () => {
    await tryTheme("night.css");
    await keepTheme();
    expect(kept).toEqual(["night.css"]);
    expect(userTheme.trial).toBeNull();
    expect(userTheme.applied).toBe("night.css");
    vi.advanceTimersByTime(KEEP_SECONDS * 2000);
    expect(style()?.textContent).toBe(files["night.css"]);
  });

  it("reverts to no theme without an answer in 15 seconds", async () => {
    state.chosen = "day.css";
    await startUserTheme();
    await tryTheme("night.css");
    themeChanged.mockClear();
    vi.advanceTimersByTime(KEEP_SECONDS * 1000 - 1);
    expect(style()).toBeDefined();
    await vi.advanceTimersByTimeAsync(1);
    expect(style()).toBeUndefined();
    expect(userTheme.trial).toBeNull();
    expect(userTheme.applied).toBeNull();
    expect(kept).toEqual([null]);
    expect(themeChanged).toHaveBeenCalledTimes(1);
  });

  it("reverts at once when the user says so", async () => {
    await tryTheme("night.css");
    await revertTheme();
    expect(style()).toBeUndefined();
    expect(kept).toEqual([null]);
    vi.advanceTimersByTime(KEEP_SECONDS * 2000);
    expect(kept).toEqual([null]);
  });

  it("replaces the theme on trial, with one <style> and a fresh countdown", async () => {
    await tryTheme("night.css");
    vi.advanceTimersByTime(10_000);
    await tryTheme("day.css");
    expect(head.filter((el) => el.id === STYLE_ID)).toHaveLength(1);
    expect(style()?.textContent).toBe(files["day.css"]);
    expect(userTheme.trial).toMatchObject({ name: "day.css", secondsLeft: KEEP_SECONDS });
    vi.advanceTimersByTime(10_000);
    expect(userTheme.trial?.secondsLeft).toBe(KEEP_SECONDS - 10);
  });

  it("leaves what is applied alone when the file cannot be read", async () => {
    state.chosen = "day.css";
    await startUserTheme();
    await expect(tryTheme("gone.css")).rejects.toThrow("gone.css");
    expect(style()?.textContent).toBe(files["day.css"]);
    expect(userTheme.trial).toBeNull();
  });
});

describe("no theme", () => {
  it("removes the theme and stores that there is none", async () => {
    state.chosen = "night.css";
    await startUserTheme();
    themeChanged.mockClear();
    await chooseNoTheme();
    expect(style()).toBeUndefined();
    expect(kept).toEqual([null]);
    expect(themeChanged).toHaveBeenCalledTimes(1);
  });

  it("ends a trial", async () => {
    await tryTheme("night.css");
    await chooseNoTheme();
    expect(userTheme.trial).toBeNull();
    vi.advanceTimersByTime(KEEP_SECONDS * 2000);
    expect(kept).toEqual([null]);
  });
});

describe("leaving the workspace", () => {
  it("removes the theme and keeps the stored choice", async () => {
    state.chosen = "night.css";
    await startUserTheme();
    stopUserTheme();
    expect(style()).toBeUndefined();
    expect(kept).toEqual([]);
  });

  it("ends a trial without keeping it", async () => {
    await tryTheme("night.css");
    stopUserTheme();
    vi.advanceTimersByTime(KEEP_SECONDS * 2000);
    expect(userTheme.trial).toBeNull();
    expect(kept).toEqual([]);
  });
});
