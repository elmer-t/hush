import { syntaxTree } from "@codemirror/language";
import { StateEffect, StateField, type EditorState, type Extension, type Transaction } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import type { DocRange } from "$lib/liveDecorations";
import { findWords, LETTER, misspelled, normalizeWord, wordRangeAt, type SpellResults, type SpellWord } from "$lib/spellWords";

/**
 * Wavy underlines under misspelled words (#319), in Source and Live. What is checked is in
 * `spellWords.ts`. The check runs after a pause, never in the keystroke: until then the
 * underlines there are move along with the text.
 */

/** After the last edit. */
const TYPING_PAUSE_MS = 300;
/** After the last scroll, or when the parser got further. */
const SCROLL_PAUSE_MS = 100;

export const setWrong = StateEffect.define<readonly SpellWord[]>();

type Underlines = {
  wrong: DecorationSet;
  /** The word being typed, not underlined until the cursor leaves it. */
  typing: DocRange | null;
};

/** The word is in the mark, to see after an edit whether it is still the text there. */
const underline = (word: string) => Decoration.mark({ class: "cm-misspelled", word });

function typingAfter(typing: DocRange | null, tr: Transaction): DocRange | null {
  const { main } = tr.state.selection;
  if (!main.empty) return null;
  if (tr.docChanged) {
    let atCursor = false;
    tr.changes.iterChangedRanges((_fromA, _toA, fromB, toB) => (atCursor ||= fromB <= main.head && toB >= main.head));
    if (atCursor) return wordRangeAt(tr.state, main.head);
    if (typing) typing = { from: tr.changes.mapPos(typing.from, 1), to: tr.changes.mapPos(typing.to, -1) };
  }
  return typing && main.head >= typing.from && main.head <= typing.to ? typing : null;
}

/** Moves the underlines along, without those whose word was corrected or grew into another. */
function moveAlong(wrong: DecorationSet, tr: Transaction): DecorationSet {
  const { doc } = tr.state;
  return wrong.map(tr.changes).update({
    filter: (from, to, mark) =>
      normalizeWord(doc.sliceString(from, to)) === mark.spec.word &&
      !LETTER.test(doc.sliceString(Math.max(0, from - 1), from)) &&
      !LETTER.test(doc.sliceString(to, to + 1)),
  });
}

/** Outside the plugin, so the underlines stay while `spellCheck` is set up again. */
export const underlines = StateField.define<Underlines>({
  create: () => ({ wrong: Decoration.none, typing: null }),
  update(value, tr) {
    let { wrong } = value;
    if (tr.docChanged) wrong = moveAlong(wrong, tr);
    for (const e of tr.effects) {
      if (e.is(setWrong)) wrong = Decoration.set(e.value.map((w) => underline(w.word).range(w.from, w.to)));
    }
    const typing = tr.docChanged || tr.selection ? typingAfter(value.typing, tr) : value.typing;
    return wrong === value.wrong && typing === value.typing ? value : { wrong, typing };
  },
  provide: (field) =>
    EditorView.decorations.from(field, ({ wrong, typing }) =>
      typing ? wrong.update({ filterFrom: typing.from, filterTo: typing.to, filter: () => false }) : wrong,
    ),
});

/** An underlined word and its place; `word` is what the dictionary was asked about. */
export type Misspelled = DocRange & { word: string };

/** The misspelled word at `pos`, ends included, or null. For the menu on it (#320). */
export function misspelledAt(state: EditorState, pos: number): Misspelled | null {
  const field = state.field(underlines, false);
  let found: Misspelled | null = null;
  field?.wrong.between(pos, pos, (from, to, mark) => {
    found = { from, to, word: mark.spec.word };
    return false;
  });
  return found;
}

const theme = EditorView.theme({
  ".cm-misspelled": {
    textDecoration: "underline wavy var(--misspelled) 1px",
    textUnderlineOffset: "3px",
    textDecorationSkipInk: "none",
  },
  // The current match is light in the dark theme too, so there the line has the text's colour.
  ".cm-searchMatch-selected .cm-misspelled": { textDecorationColor: "var(--mark-current-text)" },
});

/**
 * Checks the visible words against `results`. Set it up again (a new call, through a
 * compartment) after `results.clear()`: the note is then checked anew.
 */
export function spellCheck(results: SpellResults): Extension {
  const plugin = ViewPlugin.fromClass(
    class {
      timer: ReturnType<typeof setTimeout> | undefined;
      gone = false;

      constructor(readonly view: EditorView) {
        this.schedule(0);
      }

      update(u: ViewUpdate) {
        if (u.docChanged) this.schedule(TYPING_PAUSE_MS);
        else if (u.viewportChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) this.schedule(SCROLL_PAUSE_MS);
      }

      destroy() {
        this.gone = true;
        clearTimeout(this.timer);
      }

      schedule(ms: number) {
        clearTimeout(this.timer);
        this.timer = setTimeout(() => void this.check(), ms);
      }

      /**
       * Underlines what is known to be wrong, after asking about the words that aren't
       * known yet. The words are found again when the answer is there: only the answers
       * are kept from before, never a place in the text.
       */
      async check() {
        if (this.view.composing) return this.schedule(TYPING_PAUSE_MS);
        const { unknown } = this.look();
        if (unknown.length > 0) await results.request(unknown);
        if (this.gone) return;
        const { wrong } = this.look();
        if (!this.shows(wrong)) this.view.dispatch({ effects: setWrong.of(wrong) });
      }

      look() {
        return misspelled(findWords(this.view.state, this.view.visibleRanges), results.isRight);
      }

      /** Whether exactly these underlines are there already, as after most pauses. */
      shows(wrong: readonly SpellWord[]): boolean {
        const { wrong: shown } = this.view.state.field(underlines);
        if (shown.size !== wrong.length) return false;
        const it = shown.iter();
        for (const w of wrong) {
          if (it.from !== w.from || it.to !== w.to || it.value?.spec.word !== w.word) return false;
          it.next();
        }
        return true;
      }
    },
  );
  // The find matches have a lower precedence, so their marks are around these: see `theme`.
  return [underlines, plugin, theme];
}
