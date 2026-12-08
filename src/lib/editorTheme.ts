import { HighlightStyle } from "@codemirror/language";
import { EditorView } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";

/**
 * The editor's themes and highlight style, made once for the app. Each call of
 * `EditorView.theme` or `HighlightStyle.define` makes a style module with class names of
 * its own, and an editor adds the modules it has not seen to the document's style sheet,
 * where they stay. Made per editor (one is mounted for every note that opens), they would
 * add rules on every open: the browser then works out the style of the whole page again,
 * which takes longer the more rows the note tree shows, and the rules pile up.
 */

/** Source: the markdown's own tokens. */
export const sourceHighlight = HighlightStyle.define([
  // The source is monospaced, so headings stand out by weight alone.
  { tag: [t.heading1, t.heading2, t.heading3, t.heading4, t.heading5, t.heading6], fontWeight: "600" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strong, fontWeight: "600" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  { tag: [t.link, t.url], color: "var(--accent)" },
  { tag: [t.processingInstruction, t.meta, t.contentSeparator, t.quote, t.list], color: "var(--muted)" },
]);

/** Source: the monospaced page. */
export const sourceTheme = EditorView.theme({
  "&": { height: "100%", color: "var(--text)", backgroundColor: "var(--code)" },
  ".cm-scroller": { fontFamily: "var(--mono)", fontSize: "var(--editor-source-size)", lineHeight: "var(--editor-source-line)" },
  ".cm-content": { padding: "20px 0", caretColor: "var(--text)" },
  ".cm-line": { padding: "0 24px" },
  ".cm-cursor": { borderLeftColor: "var(--text)" },
  ".cm-activeLine": { backgroundColor: "var(--hover)" },
});

/** The rule for the text column in reading mode: `data-reading` is on the note around the editor. */
export const READING = "[data-reading] & .cm-content";

/** Both modes. */
export const editorTheme = EditorView.theme({
  "&.cm-focused": { outline: "none" },
  // The first selector is as specific as CodeMirror's own rule for a focused editor, which
  // otherwise wins with its light lavender, in the dark theme too (#245).
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "var(--text-selection)",
  },
  // CodeMirror's default colours (#254). It ships a light and a dark set, and the editor
  // always has the light class, so each default is replaced here from the tokens, with
  // CodeMirror's own selector: equally specific and later, so it wins in both schemes.
  // `editorTheme.test.ts` fails when a default is not covered, as after an update.
  ".cm-content": { caretColor: "var(--text)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--text)" },
  ".cm-activeLine": { backgroundColor: "var(--hover)" },
  ".cm-specialChar": { color: "var(--danger)" },
  ".cm-placeholder": { color: "var(--muted)" },
  ".cm-selectionMatch": { backgroundColor: "var(--selection-match)" },
  "&.cm-focused .cm-matchingBracket": { backgroundColor: "color-mix(in srgb, var(--ok) 30%, transparent)" },
  "&.cm-focused .cm-nonmatchingBracket": { backgroundColor: "color-mix(in srgb, var(--danger) 30%, transparent)" },
  ".cm-foldPlaceholder": { backgroundColor: "var(--seg)", borderColor: "var(--border)", color: "var(--muted)" },
  ".cm-gutters": { backgroundColor: "var(--panel)", color: "var(--muted)", borderColor: "var(--border)" },
  ".cm-activeLineGutter": { backgroundColor: "var(--hover)" },
  ".cm-highlightSpace": { background: "radial-gradient(circle at 50% 55%, var(--muted) 20%, transparent 0) no-repeat" },
  ".cm-trailingSpace": { backgroundColor: "color-mix(in srgb, var(--danger) 33%, transparent)" },
  ".cm-panels-top": { borderBottomColor: "var(--border)" },
  ".cm-panels-bottom": { borderTopColor: "var(--border)" },
  ".cm-button": { backgroundImage: "none", backgroundColor: "var(--raised)", borderColor: "var(--border-strong)" },
  ".cm-button:active": { backgroundImage: "none", backgroundColor: "var(--hover)" },
  ".cm-textfield": { backgroundColor: "var(--surface)", borderColor: "var(--border-strong)" },
  // Find: the note's find bar drives CodeMirror's search, whose own panel stays hidden.
  ".cm-panels": { display: "none", backgroundColor: "var(--panel)", color: "var(--text)" },
  "& .cm-searchMatch": { backgroundColor: "var(--mark)", color: "var(--mark-text)", borderRadius: "var(--radius-2xs)" },
  "& .cm-searchMatch-selected, & .cm-searchMatch.cm-searchMatch-selected": {
    backgroundColor: "var(--mark-current)",
    color: "var(--mark-current-text)",
  },
  // Reading mode (#266): the text in one centred column. On the content, not the scroller,
  // so the scrollbar stays at the window's edge. One step stronger than the modes' own
  // `.cm-content` rules (Live caps its column too), which it replaces.
  [READING]: { width: "100%", maxWidth: "var(--reading-width)", marginLeft: "auto", marginRight: "auto" },
});
