import { describe, expect, it } from "vitest";
import { exitHint, isFullscreenKey } from "$lib/fullscreen";
import { key } from "$lib/testing/keys";

const F = { key: "F", code: "KeyF" };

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
