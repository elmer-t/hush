// The menu on a misspelled word (#320): when it opens, and correcting the word.
// `MarkdownEditor.svelte` shows it.

import { isolateHistory } from "@codemirror/commands";
import { type Extension, Prec } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { misspelledAt, type Misspelled } from "$lib/spellCheck";
import { normalizeWord } from "$lib/spellWords";

/**
 * Calls `open` for a right-click on an underlined word, and for Shift+F10 or the Menu key
 * with the cursor in one, with the viewport position for the menu. Everywhere else the
 * webview's own menu opens, with cut, copy and paste.
 */
export function spellMenu(open: (word: Misspelled, x: number, y: number) => void): Extension {
  const atCursor = (view: EditorView): boolean => {
    const { head } = view.state.selection.main;
    const word = misspelledAt(view.state, head);
    const at = word && view.coordsAtPos(word.from);
    if (!at) return false;
    open(word, at.left, at.bottom);
    return true;
  };
  return [
    EditorView.domEventHandlers({
      contextmenu(e, view) {
        const mark = (e.target as Element).closest?.(".cm-misspelled");
        const word = mark && misspelledAt(view.state, view.posAtDOM(mark));
        if (!word) return false;
        e.preventDefault();
        open(word, e.clientX, e.clientY);
        return true;
      },
    }),
    Prec.high(keymap.of([{ key: "Shift-F10", run: atCursor }, { key: "ContextMenu", run: atCursor }])),
  ];
}

/** Puts `correction` in the place of `word`, as one undo step, unless the text there changed. */
export function correct(view: EditorView, { from, to, word }: Misspelled, correction: string): void {
  const text = view.state.sliceDoc(from, to);
  if (normalizeWord(text) !== word) return;
  const insert = text.includes("’") ? correction.replaceAll("'", "’") : correction;
  view.dispatch({
    changes: { from, to, insert },
    selection: { anchor: from + insert.length },
    annotations: isolateHistory.of("full"),
    userEvent: "input.spelling",
  });
}
