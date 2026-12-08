import { afterEach, describe, expect, it, vi } from "vitest";
import { exitHint, isFullscreenKey, isReadingKey, leavesReadingOnEscape, ReadingMode, readingAvailable } from "$lib/readingMode.svelte";

/** A keydown as the handlers see it; `target` is what `closest` is asked on. */
function key(
  init: Partial<Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "isComposing" | "defaultPrevented">>,
  closest: (selector: string) => boolean = () => false,
): KeyboardEvent {
  const target = { closest: (s: string) => (closest(s) ? {} : null) };
  return {
    key: "",
    code: "",
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    isComposing: false,
    defaultPrevented: false,
    target,
    ...init,
  } as unknown as KeyboardEvent;
}

const F = { key: "F", code: "KeyF" };

describe("the reading mode shortcut", () => {
  it("is Ctrl+Shift+F on Windows and Linux", () => {
    expect(isReadingKey(key({ ...F, ctrlKey: true, shiftKey: true }), false)).toBe(true);
    // A layout that types something else on the F key still has the F key.
    expect(isReadingKey(key({ key: "A", code: "KeyF", ctrlKey: true, shiftKey: true }), false)).toBe(true);
  });

  it("is Cmd+Shift+F on a Mac", () => {
    expect(isReadingKey(key({ ...F, metaKey: true, shiftKey: true }), true)).toBe(true);
    expect(isReadingKey(key({ ...F, ctrlKey: true, shiftKey: true }), true)).toBe(false);
  });

  it("is not Find (no Shift), nor any other combination", () => {
    expect(isReadingKey(key({ key: "f", code: "KeyF", ctrlKey: true }), false)).toBe(false);
    expect(isReadingKey(key({ ...F, ctrlKey: true, shiftKey: true, altKey: true }), false)).toBe(false);
    expect(isReadingKey(key({ ...F, ctrlKey: true, metaKey: true, shiftKey: true }), false)).toBe(false);
    expect(isReadingKey(key({ ...F, metaKey: true, shiftKey: true }), false)).toBe(false);
    expect(isReadingKey(key({ key: "R", code: "KeyR", ctrlKey: true, shiftKey: true }), false)).toBe(false);
  });
});

describe("the full screen shortcut", () => {
  it("is F11 on Windows and Linux", () => {
    expect(isFullscreenKey(key({ key: "F11", code: "F11" }), false)).toBe(true);
    expect(isFullscreenKey(key({ key: "F11", code: "F11", shiftKey: true }), false)).toBe(false);
    expect(isFullscreenKey(key({ key: "F11", code: "F11", ctrlKey: true }), false)).toBe(false);
  });

  it("is Ctrl+Cmd+F on a Mac, where F11 shows the desktop", () => {
    expect(isFullscreenKey(key({ ...F, ctrlKey: true, metaKey: true }), true)).toBe(true);
    expect(isFullscreenKey(key({ key: "F11", code: "F11" }), true)).toBe(false);
    expect(isFullscreenKey(key({ ...F, ctrlKey: true, metaKey: true, shiftKey: true }), true)).toBe(false);
    expect(isFullscreenKey(key({ ...F, ctrlKey: true, metaKey: true }), false)).toBe(false);
  });

  it("is not Esc", () => {
    expect(isFullscreenKey(key({ key: "Escape", code: "Escape" }), false)).toBe(false);
    expect(isFullscreenKey(key({ key: "Escape", code: "Escape" }), true)).toBe(false);
  });

  it("names itself in the hint", () => {
    expect(exitHint(false)).toBe("Press F11 to exit full screen");
    expect(exitHint(true)).toBe("Press Ctrl ⌘ F to exit full screen");
  });
});

describe("where reading mode works", () => {
  it("is the note view with a note open", () => {
    expect(readingAvailable("note", true)).toBe(true);
  });

  it("is not Graph, Settings, Import, Trash, nor the note view without a note", () => {
    for (const view of ["graph", "settings", "import", "trash"] as const) {
      expect(readingAvailable(view, true), view).toBe(false);
    }
    expect(readingAvailable("note", false)).toBe(false);
  });
});

describe("Esc in reading mode", () => {
  const esc = (init: Parameters<typeof key>[0] = {}, closest?: (s: string) => boolean) =>
    leavesReadingOnEscape(key({ key: "Escape", code: "Escape", ...init }, closest));

  it("leaves it from the editor, which is contenteditable", () => {
    expect(esc({}, (s) => s.includes("[contenteditable]") && !s.includes("input"))).toBe(true);
    expect(esc()).toBe(true);
  });

  it("does not when something else used it: the find bar, a menu, CodeMirror", () => {
    expect(esc({ defaultPrevented: true })).toBe(false);
  });

  it("does not from a field, a dialog or a menu", () => {
    const inside = (part: string) => (s: string) => s.split(",").map((x) => x.trim()).includes(part);
    for (const part of ["input", "textarea", "select", "dialog", "[role=menu]", "[role=dialog]"]) {
      expect(esc({}, inside(part)), part).toBe(false);
    }
  });

  it("does not while composing, nor with a modifier, nor for another key", () => {
    expect(esc({ isComposing: true })).toBe(false);
    expect(esc({ shiftKey: true })).toBe(false);
    expect(esc({ ctrlKey: true })).toBe(false);
    expect(leavesReadingOnEscape(key({ key: "Enter" }))).toBe(false);
  });
});

describe("ReadingMode", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("turns on and off with the shortcut where it works", () => {
    const reading = new ReadingMode();
    expect(reading.toggle("note", true)).toBe(true);
    expect(reading.on).toBe(true);
    expect(reading.toggle("note", true)).toBe(false);
    expect(reading.on).toBe(false);
  });

  it("does nothing where it doesn't work", () => {
    const reading = new ReadingMode();
    expect(reading.toggle("graph", true)).toBe(false);
    expect(reading.toggle("note", false)).toBe(false);
    expect(reading.on).toBe(false);
  });

  it("goes off when the view no longer has a note, and stays off after", () => {
    const reading = new ReadingMode();
    reading.toggle("note", true);
    reading.follow("note", true);
    expect(reading.on).toBe(true);
    reading.follow("graph", true);
    expect(reading.on).toBe(false);
    reading.follow("note", true);
    expect(reading.on).toBe(false);
  });

  it("starts off: it isn't kept across restarts or locks", () => {
    const store = new Map<string, string>([["hush.reading", "true"]]);
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: vi.fn() });
    expect(new ReadingMode().on).toBe(false);
  });

  it("writes nothing to the stored layout", () => {
    const setItem = vi.fn();
    const removeItem = vi.fn();
    vi.stubGlobal("localStorage", { getItem: () => null, setItem, removeItem });
    const reading = new ReadingMode();
    reading.toggle("note", true);
    reading.follow("note", true);
    reading.follow("settings", true);
    reading.toggle("note", true);
    reading.off();
    expect(setItem).not.toHaveBeenCalled();
    expect(removeItem).not.toHaveBeenCalled();
  });
});
