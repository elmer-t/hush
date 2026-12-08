// Full screen (#266): the window over the whole monitor, like a browser's F11. Hush's own
// panels stay; reading mode (readingMode.svelte.ts) is the way to hide them.

export type Keys = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">;

/** The F key, also on a layout that types something else there. */
export const fKey = (e: Keys) => e.code === "KeyF" || e.key.toLowerCase() === "f";

export const isMac = () => typeof navigator !== "undefined" && /Mac/.test(navigator.userAgent);

/** F11, as in a browser; Ctrl+Cmd+F on a Mac, where F11 shows the desktop. */
export function isFullscreenKey(e: Keys, mac: boolean): boolean {
  if (mac) return e.ctrlKey && e.metaKey && !e.shiftKey && !e.altKey && fKey(e);
  return e.key === "F11" && !e.ctrlKey && !e.metaKey && !e.shiftKey && !e.altKey;
}

/** The line shown for a moment on entering full screen. */
export const exitHint = (mac: boolean) => `Press ${mac ? "Ctrl ⌘ F" : "F11"} to exit full screen`;

/** How long the hint stays; its fade in +layout.svelte takes the same time. */
export const HINT_MS = 2000;
