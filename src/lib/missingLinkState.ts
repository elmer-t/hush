import { StateEffect, StateField, type EditorState } from "@codemirror/state";

/**
 * Which wikilink targets of the open note name no note (#322), as the Live editor last
 * heard from the vault. Kept apart from `missingLinks.ts`, which fills it, so that
 * `liveDecorations.ts` can read it without importing the lookup.
 *
 * The targets are spelled as written between `[[` and `]]` (without heading or alias):
 * what `parseWikilink` calls `target`.
 */

/** Replaces the set of missing targets. */
export const setMissingLinks = StateEffect.define<ReadonlySet<string>>();

const NONE: ReadonlySet<string> = new Set();

export const missingLinksField = StateField.define<ReadonlySet<string>>({
  create: () => NONE,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setMissingLinks)) value = e.value;
    return value;
  },
});

/** The missing targets; none in an editor that does not look links up. */
export function missingLinksOf(state: EditorState): ReadonlySet<string> {
  return state.field(missingLinksField, false) ?? NONE;
}

/** On a wikilink, next to `cm-live-wikilink`, while its target names no note. */
export const MISSING_LINK_CLASS = "cm-live-wikilink-missing";
