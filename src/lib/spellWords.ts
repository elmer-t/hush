// The words of a note that are checked for spelling (#319): which ones there are, which
// parts of the markdown are skipped, and which are wrong given what the backend answered.
// Works on the editor state alone, for both modes: Source and Live parse the same markdown,
// but only Live has nodes for wikilinks. `spellCheck.ts` draws the result.

import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import { frontmatterRange, type DocRange } from "$lib/liveDecorations";
import { parseWikilink } from "$lib/wikilink";

/** A word as it is asked about; `from` and `to` are where it stands in the note. */
export type SpellWord = DocRange & {
  /** With straight apostrophes and composed accents, so `foto’s` and `foto's` are one word. */
  word: string;
  /** Followed by a full stop, so it can be an abbreviation the dictionary has with it (`enz.`). */
  dot: boolean;
};

/** Nodes whose text is not prose. A link's shown text is, so `Link` and `Image` are entered. */
const SKIPPED = new Set([
  "FencedCode",
  "CodeBlock",
  "InlineCode",
  "URL",
  "Autolink",
  "LinkTitle",
  "LinkLabel",
  "LinkReference",
  "HTMLTag",
  "HTMLBlock",
  "Comment",
  "CommentBlock",
  "ProcessingInstruction",
  "ProcessingInstructionBlock",
  "Entity",
  "Emoji",
  "TaskMarker",
]);

/** Letters and digits, with an apostrophe, hyphen or underscore only between them. */
const WORD = /[\p{L}\p{M}\p{N}]+(?:['’_-][\p{L}\p{M}\p{N}]+)*/gu;
const WORD_CHAR = /[\p{L}\p{M}\p{N}'’_-]/u;
export const LETTER = /[\p{L}\p{M}\p{N}]/u;
/**
 * `[[wikilinks]]`, embeds, `[!callout]` types, `#tags` (after what `TAG` in markdown.rs
 * allows before one), and what the parser leaves as text: addresses, paths and file names. The repeats are bounded: a line can be one long string without spaces.
 */
const NOT_PROSE = /!?\[\[[^[\]\n]*\]\]|\[![^[\]\n]*\]|(?<![^\s(,;])#[\p{L}\p{N}_/-]+|[a-z][a-z0-9+.-]{1,20}:\/\/\S+|[\p{L}\p{N}._+-]{1,64}@[\p{L}\p{N}-]+\.[\p{L}\p{N}.-]+|(?:[\p{L}\p{N}_-]{1,64}[/\\]){0,20}[\p{L}\p{N}_-]{1,64}(?:\.[\p{L}\p{N}_-]{1,64})+/giu;

/** How far a visible range that starts or ends inside a long line is widened to whole words. */
const WIDEN = 100;

export const normalizeWord = (text: string) => text.replaceAll("’", "'").normalize("NFC");

/** `range` widened to the spaces around it: a very long line is drawn in pieces. */
function widen(state: EditorState, { from, to }: DocRange): DocRange {
  const first = state.doc.lineAt(from);
  const last = state.doc.lineAt(to);
  const before = state.sliceDoc(Math.max(first.from, from - WIDEN), from);
  const after = state.sliceDoc(to, Math.min(last.to, to + WIDEN));
  const end = after.search(/\s/);
  return { from: from - (before.length - (before.search(/\S*$/) || 0)), to: to + (end < 0 ? after.length : end) };
}

/** The parts of `from`..`to` that are not prose, by the syntax tree and by `NOT_PROSE`. */
function skippedRanges(state: EditorState, { from, to }: DocRange, text: string): DocRange[] {
  const skipped: DocRange[] = [];
  syntaxTree(state).iterate({
    from,
    to,
    enter(node) {
      if (!SKIPPED.has(node.name)) return;
      skipped.push({ from: node.from, to: node.to });
      return false;
    },
  });
  for (const m of text.matchAll(NOT_PROSE)) {
    const start = from + m.index;
    const link = m[0].startsWith("[[") ? parseWikilink(m[0], 0) : null;
    // An alias is the user's own text; without one the link shows its target.
    const end = link && m[0].includes("|") && link.textFrom > m[0].indexOf("|") ? start + link.textFrom : start + m[0].length;
    skipped.push({ from: start, to: end });
  }
  return skipped.sort((a, b) => a.from - b.from);
}

const isMarker = (char: string | undefined) => char !== undefined && "*_~=".includes(char);

/**
 * Whether markup joins the word to more letters (`**on**zeker`): then it is only a part of
 * one. One `=` is no markup, as in `key=value`.
 */
function isFragment(text: string, start: number, end: number): boolean {
  let a = start;
  while (isMarker(text[a - 1])) a--;
  let b = end;
  while (isMarker(text[b])) b++;
  const joins = (markers: string, beyond: string | undefined) =>
    markers !== "" && markers !== "=" && beyond !== undefined && LETTER.test(beyond);
  return joins(text.slice(a, start), text[a - 1]) || joins(text.slice(end, b), text[b]);
}

/**
 * The words of `ranges` (the visible ranges) to check, in document order. Left out besides
 * the markup above: frontmatter, words with a digit or an underscore, and single letters,
 * which also takes care of `'s avonds` and `'t`.
 */
export function findWords(state: EditorState, ranges: readonly DocRange[]): SpellWord[] {
  const words: SpellWord[] = [];
  const fmEnd = frontmatterRange(state.doc)?.to ?? 0;
  let done = fmEnd;
  for (const visible of ranges) {
    if (visible.to <= done) continue;
    const range = widen(state, { from: Math.max(visible.from, done), to: visible.to });
    range.from = Math.max(range.from, done);
    done = range.to;
    const text = state.sliceDoc(range.from, range.to);
    const skipped = skippedRanges(state, range, text);
    let next = 0;
    for (const m of text.matchAll(WORD)) {
      let start = m.index;
      const end = start + m[0].length;
      while (next < skipped.length && skipped[next].to <= range.from + start) next++;
      // Ranges can nest or overlap, so the ones after the first are looked at too.
      let inside = false;
      for (let i = next; i < skipped.length && skipped[i].from < range.from + end; i++) {
        if (skipped[i].to > range.from + start) inside = true;
      }
      if (inside || /[\p{N}_]/u.test(m[0]) || isFragment(text, start, end)) continue;
      // `'s-Gravenhage`: here the apostrophe is part of the word.
      if (/^s-/i.test(m[0]) && /['’]/.test(text[start - 1] ?? "")) start--;
      const word = normalizeWord(text.slice(start, end));
      if ([...word].length < 2) continue;
      words.push({ from: range.from + start, to: range.from + end, word, dot: text[end] === "." });
    }
  }
  return words;
}

/** The parts of a hyphenated word, with their places; null for a word that has none. */
function parts(w: SpellWord): SpellWord[] | null {
  if (!w.word.includes("-") || w.word.startsWith("'")) return null;
  // Composing an accent made the word shorter than its text, so the places of the parts
  // aren't known: each stands for the whole word.
  if (w.word.length !== w.to - w.from) {
    return w.word.split("-").flatMap((word) => (word.length < 2 ? [] : [{ ...w, word, dot: false }]));
  }
  let at = w.from;
  return w.word.split("-").flatMap((word) => {
    const from = at;
    at += word.length + 1;
    return word.length < 2 ? [] : [{ from, to: from + word.length, word, dot: false }];
  });
}

/** What is known about a word: right, wrong, or undefined when it was never asked. */
export type Lookup = (word: string) => boolean | undefined;

/**
 * The wrong words among `words`, and the ones that must be asked about first. A hyphenated
 * word the dictionary doesn't have is right when its parts are; else its wrong parts are named.
 */
export function misspelled(words: readonly SpellWord[], isRight: Lookup): { wrong: SpellWord[]; unknown: string[] } {
  const wrong: SpellWord[] = [];
  const unknown = new Set<string>();
  const ask = (word: string) => {
    const right = isRight(word);
    if (right === undefined) unknown.add(word);
    return right;
  };
  for (const w of words) {
    const right = ask(w.word);
    if (right) continue;
    const abbreviation = w.dot ? ask(`${w.word}.`) : false;
    const pieces = parts(w);
    const wrongPieces = pieces?.filter((p) => ask(p.word) === false) ?? [w];
    if (right === undefined || abbreviation !== false) continue;
    if (wrongPieces.some((p) => p.from === w.from && p.to === w.to)) wrong.push(w);
    else wrong.push(...wrongPieces);
  }
  return { wrong, unknown: [...unknown] };
}

/** The word touching `pos`, ends included, or null. */
export function wordRangeAt(state: EditorState, pos: number): DocRange | null {
  const line = state.doc.lineAt(pos);
  let from = pos - line.from;
  let to = from;
  while (from > 0 && WORD_CHAR.test(line.text[from - 1])) from--;
  while (to < line.text.length && WORD_CHAR.test(line.text[to])) to++;
  return from === to ? null : { from: line.from + from, to: line.from + to };
}

/**
 * Whether `word` is one of the user's own words. One in lowercase also stands for the word
 * with a capital, as at the start of a sentence; one with a capital, a name, does not stand
 * for the word without. All capitals are fine for both.
 */
export function isOwnWord(own: ReadonlySet<string>, word: string): boolean {
  if (own.has(word)) return true;
  const lower = word.toLowerCase();
  if (own.has(lower) && (word === capitalized(lower) || word === capitalizedIJ(lower))) return true;
  return word === word.toUpperCase() && [...own].some((w) => w.toUpperCase() === word);
}

/** `IJsbeer`: in Dutch `ij` is one letter. */
const capitalizedIJ = (lower: string) => lower.replace(/^ij/, "IJ");

function capitalized(lower: string): string {
  const [first = "", ...rest] = lower;
  return first.toUpperCase() + rest.join("");
}

/**
 * What the backend answered, per word, for the languages in use. In memory only: words are
 * note content, and the reload on lock discards them.
 */
export class SpellResults {
  #right = new Map<string, boolean>();
  /** The words being asked about, with the call that will answer. */
  #asked = new Map<string, Promise<void>>();
  #ask: (words: string[]) => Promise<string[]>;
  #isOwn: (word: string) => boolean;

  /**
   * `ask` resolves to the wrong ones among the words it is given; `isOwn` names the ones
   * that are right whatever it says, and are not asked about.
   */
  constructor(ask: (words: string[]) => Promise<string[]>, isOwn: (word: string) => boolean = () => false) {
    this.#ask = ask;
    this.#isOwn = isOwn;
  }

  isRight: Lookup = (word) => this.#isOwn(word) || this.#right.get(word);

  /**
   * Asks about the words that are neither known nor being asked, and resolves when all of
   * `words` are answered. Never throws: after a failure the words stay unknown, are not
   * underlined, and are asked again at the next check.
   */
  async request(words: readonly string[]): Promise<void> {
    const asked = this.#asked;
    const fresh = words.filter((w) => !this.#right.has(w) && !asked.has(w));
    if (fresh.length > 0) {
      const call = this.#learn(fresh, asked);
      for (const w of fresh) asked.set(w, call);
    }
    await Promise.all(words.map((w) => asked.get(w)));
  }

  async #learn(words: string[], asked: Map<string, Promise<void>>): Promise<void> {
    const right = this.#right;
    try {
      const wrong = new Set(await this.#ask(words));
      // After `clear` these are maps nobody reads any more: a late answer is dropped with them.
      for (const w of words) right.set(w, !wrong.has(w));
    } catch {
      // The words stay unknown.
    } finally {
      for (const w of words) asked.delete(w);
    }
  }

  /** Forgets every answer: other languages are in use. */
  clear() {
    this.#right = new Map();
    this.#asked = new Map();
  }
}
