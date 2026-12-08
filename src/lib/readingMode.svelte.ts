// Reading mode (#266): the workspace's panels hidden around the open note. Full screen,
// the window's own state, is in fullscreen.ts; the two are independent and combine.

import { fKey, type Keys } from "$lib/fullscreen";

/** Ctrl+Shift+F, Cmd+Shift+F on a Mac. Find (Ctrl+F) has no Shift, so the two never meet. */
export function isReadingKey(e: Keys, mac: boolean): boolean {
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  return mod && e.shiftKey && !e.altKey && fKey(e);
}

export type View = "note" | "graph" | "settings" | "import" | "trash";

/** Reading mode is for a note: only the note view with one open. */
export const readingAvailable = (view: View, hasNote: boolean) => view === "note" && hasNote;

/**
 * Whether an Esc that reached the window leaves reading mode: not when something else
 * used it first (the find bar, a menu, CodeMirror collapsing a selection all prevent the
 * default), and not from a field, a dialog or a menu, which keep it. The editor is
 * contenteditable and does leave.
 */
export function leavesReadingOnEscape(e: KeyboardEvent): boolean {
  if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return false;
  if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return false;
  const target = e.target as Element | null;
  return !target?.closest?.("input, textarea, select, dialog, [role=menu], [role=dialog]");
}

/**
 * Whether reading mode is on. Component state only: it is never stored, so a restart or a
 * lock (which reloads the page) starts with it off, and it hides panels on top of the
 * stored layout without changing it.
 */
export class ReadingMode {
  on = $state(false);

  /** The shortcut or the toolbar button; does nothing where reading mode doesn't work. */
  toggle(view: View, hasNote: boolean) {
    this.on = !this.on && readingAvailable(view, hasNote);
  }

  /** Leaving the note view, or the note closing, ends reading mode. */
  follow(view: View, hasNote: boolean) {
    if (this.on && !readingAvailable(view, hasNote)) this.on = false;
  }

  off() {
    this.on = false;
  }
}
