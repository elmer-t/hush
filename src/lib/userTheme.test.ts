import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ThemeState } from "$lib/api";

// The backend: theme files by name, the stored choice, and what was asked of it.
let files: Record<string, string>;
let state: ThemeState;
const kept: (string | null)[] = [];
/** What storing the choice waits for: resolved at once, unless a test holds or fails it. */
let storing: Promise<void> = Promise.resolve();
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
      await storing;
      kept.push(name);
      state = { ...state, chosen: name, paused: false };
    },
  },
}));
// The switch of safe mode: the module listens to it, and a test plays the switch.
let safeModeSwitched: (on: boolean) => void = () => {};
vi.mock("$lib/safeMode", () => ({ onSafeModeChange: (listener: (on: boolean) => void) => ((safeModeSwitched = listener), () => {}) }));
const themeChanged = vi.fn();
vi.mock("$lib/theme", () => ({ themeChanged: () => themeChanged() }));

const { KEEP_SECONDS, STYLE_ID, chooseNoTheme, keepTheme, remoteHosts, startUserTheme, stopUserTheme, tryTheme, userTheme } = await import(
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
  storing = Promise.resolve();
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
    // Read as a browser reads a URL, not as text.
    [".a{background:url(https://user@real.example/x.png)}", ["real.example"]],
    [".a{background:url(https:noslash.example/x.png)}", ["noslash.example"]],
    [".a{background:url(https://[2001:db8::1]/x.png)}", ["[2001:db8::1]"]],
    [".a{background:url( https://spaced.example/x.png )}", ["spaced.example"]],
    ['.a{content:"/*"} .b{background:url(https://after.example/x.png)}', ["after.example"]],
  ])("finds the hosts in %s", (css, hosts) => {
    expect(remoteHosts(css)).toEqual(hosts);
  });

  it.each([
    ":root { --bg: #000; }",
    ".a { background: url(data:image/png;base64,AAAA//BBBB) }",
    ".a { background: url(#x); mask: url('img/local.png') }",
    "/* from https://example.com/theme */ .a { color: red }",
    '@font-face { font-family: x; src: url("data:font/woff2;base64,d09GMgABAAAAA//8=") }',
    // An embedded SVG names its namespace; that is not a load.
    ".a { background: url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'/>\") }",
    '.a::after { content: "a//b"; } .b::after { content: "see http" }',
  ])("finds none in %s", (css) => {
    expect(remoteHosts(css)).toEqual([]);
  });
});

describe("at the start of the app", () => {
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

  it("names the hosts of a theme that refers to remote content", async () => {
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
    await chooseNoTheme();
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

describe("answers and the countdown do not cross", () => {
  /** Holds every write of the choice until released. */
  function hold() {
    let release!: () => void;
    let fail!: (e: Error) => void;
    storing = new Promise<void>((resolve, reject) => ((release = resolve), (fail = reject)));
    return { release, fail };
  }

  it("stops counting when Keep is pressed, not when the choice has been stored", async () => {
    await tryTheme("night.css");
    const { release } = hold();
    const keeping = keepTheme();
    await vi.advanceTimersByTimeAsync(KEEP_SECONDS * 2000);
    expect(style()?.textContent).toBe(files["night.css"]);
    release();
    await keeping;
    expect(kept).toEqual(["night.css"]);
    expect(userTheme.trial).toBeNull();
  });

  it("a late Keep does not end the trial of the theme chosen after it", async () => {
    await tryTheme("night.css");
    const { release } = hold();
    const keeping = keepTheme();
    await tryTheme("day.css");
    release();
    await keeping;
    expect(userTheme.trial).toMatchObject({ name: "day.css" });
    storing = Promise.resolve();
    await vi.advanceTimersByTimeAsync(KEEP_SECONDS * 1000);
    expect(style()).toBeUndefined();
    expect(kept.at(-1)).toBeNull();
  });

  it("removes the theme when Keep cannot be stored", async () => {
    await tryTheme("night.css");
    const { fail } = hold();
    const keeping = keepTheme();
    fail(new Error("could not save app config"));
    await expect(keeping).rejects.toThrow("app config");
    expect(style()).toBeUndefined();
    expect(userTheme.trial).toBeNull();
    expect(userTheme.applied).toBeNull();
  });

  it("says so when the countdown ends and that cannot be stored", async () => {
    await tryTheme("night.css");
    storing = Promise.reject(new Error("could not save app config"));
    storing.catch(() => {});
    await vi.advanceTimersByTimeAsync(KEEP_SECONDS * 1000);
    expect(style()).toBeUndefined();
    expect(userTheme.notice).toContain("could not save app config");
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

describe("safe mode going on", () => {
  it("removes the theme at once and keeps the stored choice", async () => {
    state.chosen = "night.css";
    await startUserTheme();
    expect(style()).toBeDefined();
    safeModeSwitched(true);
    expect(style()).toBeUndefined();
    expect(userTheme.applied).toBeNull();
    expect(kept).toEqual([]);
  });

  it("ends a trial without keeping it", async () => {
    await tryTheme("night.css");
    safeModeSwitched(true);
    expect(style()).toBeUndefined();
    vi.advanceTimersByTime(KEEP_SECONDS * 2000);
    expect(userTheme.trial).toBeNull();
    expect(kept).toEqual([]);
  });

  it("going off applies nothing by itself", async () => {
    state.chosen = "night.css";
    safeModeSwitched(false);
    await vi.advanceTimersByTimeAsync(100);
    expect(style()).toBeUndefined();
  });
});
