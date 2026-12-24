import { syntaxTree } from "@codemirror/language";
import { StateEffect, StateField, type EditorState, type Transaction } from "@codemirror/state";
import { parseWikilink } from "$lib/wikilink";

/**
 * Which wikilinks of the open note are drawn as links to a missing note (#322). Kept apart
 * from `missingLinks.ts`, which asks the vault, so that what draws links (`liveDecorations.ts`,
 * `liveBlocksView.ts`) can read it without importing the lookup.
 *
 * The targets are spelled as written between `[[` and `]]` (without heading or alias):
 * what `parseWikilink` calls `target`.
 */

/** Replaces the set of missing targets, as the vault last answered. */
export const setMissingLinks = StateEffect.define<ReadonlySet<string>>();

type Looks = {
  /** The targets that name no note. */
  missing: ReadonlySet<string>;
  /**
   * The links being edited (the selection touches their source), by where they start, with
   * the look each had when the cursor came: it is kept until the cursor leaves, whatever is
   * typed in the link and whatever the vault answers meanwhile.
   */
  held: ReadonlyMap<number, boolean>;
};

const NONE: Looks = { missing: new Set(), held: new Map() };

/** The links the selection touches after `tr`, each with the look it keeps. */
function heldLooks(tr: Transaction, before: Looks): Map<number, boolean> {
  // Where the links held so far are now. A link starts after text typed right in front of it.
  const moved = new Map<number, boolean>();
  for (const [from, missing] of before.held) moved.set(tr.changes.mapPos(from, 1), missing);
  const held = new Map<number, boolean>();
  const state = tr.state;
  const tree = syntaxTree(state);
  for (const range of state.selection.ranges) {
    tree.iterate({
      from: range.from,
      to: range.to,
      enter(node) {
        if (node.name !== "Wikilink") return;
        const kept = moved.get(node.from);
        if (kept !== undefined) return void held.set(node.from, kept);
        // The cursor came to a link: the look it has. A link typed just now has had none.
        const link = tr.docChanged ? null : parseWikilink(state.sliceDoc(node.from, node.to), 0);
        held.set(node.from, link !== null && before.missing.has(link.target));
      },
    });
  }
  return held;
}

const sameLooks = (a: ReadonlyMap<number, boolean>, b: ReadonlyMap<number, boolean>) =>
  a.size === b.size && [...a].every(([from, missing]) => b.get(from) === missing);

/** Changes identity only when a link's look can have changed, so drawing again can go by it. */
export const missingLinksField = StateField.define<Looks>({
  create: () => NONE,
  update(value, tr) {
    let missing = value.missing;
    for (const e of tr.effects) if (e.is(setMissingLinks)) missing = e.value;
    if (missing === value.missing && !tr.docChanged && !tr.selection && value.held.size === 0) return value;
    const held = heldLooks(tr, value);
    return missing === value.missing && sameLooks(held, value.held) ? value : { missing, held };
  },
});

/** What decides the looks; the same object for as long as no look changed. */
export function missingLinkLooks(state: EditorState): unknown {
  return state.field(missingLinksField, false);
}

/** The targets that name no note; none in an editor that does not look links up. */
export function missingLinksOf(state: EditorState): ReadonlySet<string> {
  return (state.field(missingLinksField, false) ?? NONE).missing;
}

/** Whether the wikilink to `target` that starts at `from` is drawn as a link to a missing note. */
export function drawnMissing(state: EditorState, from: number, target: string): boolean {
  const looks = state.field(missingLinksField, false) ?? NONE;
  return looks.held.get(from) ?? looks.missing.has(target);
}

/** On a wikilink, next to `cm-live-wikilink`, while it is drawn as a link to a missing note. */
export const MISSING_LINK_CLASS = "cm-live-wikilink-missing";

/**
 * Gives the wikilinks of the rendered tables under `root` the missing look, or takes it away.
 * A table is a widget drawn from its source (`liveBlocksView.ts`), so its links are not marks.
 */
export function markTableLinks(root: ParentNode, missing: ReadonlySet<string>) {
  for (const a of root.querySelectorAll<HTMLElement>("a.cm-live-wikilink")) {
    a.classList.toggle(MISSING_LINK_CLASS, missing.has(a.dataset.target ?? ""));
  }
}
