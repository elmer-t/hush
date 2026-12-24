import { syntaxTree } from "@codemirror/language";
import type { EditorState, Extension } from "@codemirror/state";
import { ViewPlugin, type EditorView, type ViewUpdate } from "@codemirror/view";
import { frontmatterRange, type DocRange } from "$lib/liveDecorations";
import { MISSING_LINK_CLASS, missingLinksField, missingLinksOf, setMissingLinks } from "$lib/missingLinkState";
import { parseWikilink } from "$lib/wikilink";

/**
 * Links to notes that do not exist look different in the Live editor (#322).
 *
 * After a note is shown, after scrolling and after a pause in typing, the targets of the
 * wikilinks in view go to the vault in one call (`missing_links`), and the answer is kept in
 * the editor's state (`missingLinkState.ts`). `liveDecorations.ts` draws a link by that state,
 * so a link is marked by what it names and never by where it was when the question was asked.
 * Until the answer is there a link has the usual look.
 *
 * Nothing here runs in a keystroke or while a note opens, and the work follows the number of
 * links in view, not the size of the note or of the vault.
 */

/** Asks the vault which of `targets` name no note; answers with those, spelled as asked. */
export type MissingLookup = (targets: string[]) => Promise<string[]>;

/**
 * The targets of the wikilinks in `ranges` that are drawn as links, each once: not the
 * frontmatter's, and not a link whose source is shown for editing (the selection touches
 * it), so a half-typed name is not looked up and the link keeps its look until the cursor
 * leaves it.
 */
export function linkTargets(state: EditorState, ranges: readonly DocRange[]): string[] {
  const fmEnd = frontmatterRange(state.doc)?.to ?? -1;
  const selection = state.selection.ranges;
  const targets = new Set<string>();
  const tree = syntaxTree(state);
  for (const { from, to } of ranges) {
    tree.iterate({
      from,
      to,
      enter(node) {
        // Embeds and anything in an image's alt text stay source (`inlineHandlers`).
        if (node.name === "Image") return false;
        if (node.name !== "Wikilink" || node.from <= fmEnd) return;
        if (selection.some((r) => r.from <= node.to && r.to >= node.from)) return;
        const link = parseWikilink(state.sliceDoc(node.from, node.to), 0);
        if (link) targets.add(link.target);
      },
    });
  }
  return [...targets];
}

/** Most targets in one call: the vault is held for the call, and opening a note waits for it. */
const BATCH = 500;

/**
 * What one editor knows about its links: the answers so far, and the lookups for the rest.
 * One lookup runs at a time. Answers are kept per target, so scrolling back asks nothing.
 */
export class MissingLinkTracker {
  /** Target to whether it is missing. */
  private known = new Map<string, boolean>();
  private missing: ReadonlySet<string> = new Set();
  /** Notes changed since the answers came: the next check asks for everything in view. */
  private stale = false;
  private running = false;
  /** The targets of a check that came while a lookup ran. */
  private waiting: readonly string[] | null = null;

  constructor(
    private readonly lookup: MissingLookup,
    /** Called with the missing targets when they changed. */
    private readonly onchange: (missing: ReadonlySet<string>) => void,
    private readonly batch = BATCH,
  ) {}

  /**
   * Notes were created, renamed, moved, trashed or restored: every answer may be wrong. The
   * links keep their look until the next `check` has its answer.
   */
  invalidate() {
    this.stale = true;
  }

  /** Looks up the `targets` (those in view) that need it. Resolves when nothing is left to do. */
  async check(targets: readonly string[]): Promise<void> {
    if (this.running) {
      this.waiting = targets;
      return;
    }
    this.running = true;
    try {
      for (let next: readonly string[] | null = targets; next; next = this.waiting) {
        this.waiting = null;
        await this.pass(next);
      }
    } finally {
      this.running = false;
    }
  }

  private async pass(targets: readonly string[]) {
    const all = this.stale;
    this.stale = false;
    const ask = [...new Set(targets)].filter((t) => all || !this.known.has(t));
    const gone = new Set<string>();
    try {
      for (let i = 0; i < ask.length; i += this.batch) {
        for (const target of await this.lookup(ask.slice(i, i + this.batch))) gone.add(target);
      }
    } catch {
      // No answer (the vault is locking, say): the links stay as they are, and are asked for again.
      this.stale ||= all;
      return;
    }
    if (this.stale) {
      // Notes changed while the answer was on its way.
      this.waiting ??= targets;
      return;
    }
    // Answers from before the change are dropped, also for links no longer in view.
    if (all) this.known.clear();
    for (const target of ask) this.known.set(target, gone.has(target));
    const missing = new Set([...this.known].filter(([, isMissing]) => isMissing).map(([target]) => target));
    if (missing.size === this.missing.size && [...missing].every((t) => this.missing.has(t))) return;
    this.missing = missing;
    this.onchange(missing);
  }
}

/**
 * Gives the wikilinks of the rendered tables under `root` the missing look, or takes it away.
 * A table is a widget drawn from its source (`liveBlocksView.ts`), so its links are not marks.
 */
export function markTableLinks(root: ParentNode, missing: ReadonlySet<string>) {
  for (const a of root.querySelectorAll<HTMLElement>("a.cm-live-wikilink")) {
    a.classList.toggle(MISSING_LINK_CLASS, missing.has(a.dataset.target ?? ""));
  }
}

/** The pause in typing, or after the cursor moved, before the links are looked up. */
const TYPING_PAUSE_MS = 300;
/** The same after scrolling, which changes what is in view many times a second. */
const SCROLL_PAUSE_MS = 100;

const editors = new Set<() => void>();

/**
 * Tells every Live editor that notes were created, renamed, moved, trashed, restored or
 * imported, so a link may name a note now that it did not before, or the reverse.
 */
export function invalidateMissingLinks() {
  for (const invalidated of editors) invalidated();
}

/** The Live editor's lookup of missing links. `lookup` is the vault's `missing_links`. */
export function missingLinks(lookup: MissingLookup): Extension {
  const plugin = ViewPlugin.fromClass(
    class {
      timer: ReturnType<typeof setTimeout> | undefined;
      destroyed = false;
      tracker: MissingLinkTracker;
      invalidated = () => {
        this.tracker.invalidate();
        this.schedule(0);
      };

      constructor(readonly view: EditorView) {
        this.tracker = new MissingLinkTracker(lookup, (missing) => {
          if (!this.destroyed) view.dispatch({ effects: setMissingLinks.of(missing) });
        });
        editors.add(this.invalidated);
        // After the first layout, which is when the editor knows what is in view.
        view.requestMeasure({ read: () => null, write: () => this.schedule(0) });
      }

      schedule(ms: number) {
        if (this.destroyed) return;
        clearTimeout(this.timer);
        this.timer = setTimeout(() => void this.tracker.check(linkTargets(this.view.state, this.view.visibleRanges)), ms);
      }

      update(u: ViewUpdate) {
        if (u.docChanged || u.selectionSet) this.schedule(TYPING_PAUSE_MS);
        else if (u.viewportChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) this.schedule(SCROLL_PAUSE_MS);
        const missing = missingLinksOf(u.state);
        if (missing !== missingLinksOf(u.startState)) markTableLinks(u.view.contentDOM, missing);
      }

      destroy() {
        this.destroyed = true;
        clearTimeout(this.timer);
        editors.delete(this.invalidated);
      }
    },
  );
  return [missingLinksField, plugin];
}
