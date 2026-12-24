<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { Compartment, EditorSelection, EditorState, Text, type Extension } from "@codemirror/state";
  import { EditorView, drawSelection, highlightActiveLine, keymap } from "@codemirror/view";
  import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
  import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
  import { syntaxHighlighting } from "@codemirror/language";
  import {
    closeSearchPanel,
    findNext,
    findPrevious,
    getSearchQuery,
    highlightSelectionMatches,
    openSearchPanel,
    replaceAll,
    replaceNext,
    search,
    searchKeymap,
    searchPanelOpen,
    SearchQuery,
    setSearchQuery,
  } from "@codemirror/search";
  import { codeHighlighting, codeLanguage } from "$lib/codeHighlight";
  import { editorTheme, sourceHighlight, sourceTheme } from "$lib/editorTheme";
  import type { FindSpec } from "$lib/find";
  import { closing } from "$lib/closing.svelte";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import EditorScrollbar from "$lib/EditorScrollbar.svelte";
  import type { EditorMode } from "$lib/layout";
  import LinkBar from "$lib/LinkBar.svelte";
  import { openLink } from "$lib/linkOpen";
  import { frontmatterRange } from "$lib/liveDecorations";
  import { liveLinks } from "$lib/liveLinks";
  import { livePreview } from "$lib/livePreview";
  import { missingLinks } from "$lib/missingLinks";
  import { spellCheck, type Misspelled } from "$lib/spellCheck";
  import { correct, spellMenu } from "$lib/spellMenu";
  import { spelling } from "$lib/spelling.svelte";
  import { errorMessage } from "$lib/api";
  import { clampPosition, type NotePosition } from "$lib/notePositions";
  import { api } from "$lib/api";
  import { imageInsertion, insertImages, type ImageInsertion } from "$lib/imageInsert";
  import { vaultImages } from "$lib/vaultImages";

  type Props = {
    doc: string;
    /** Source (the monospaced markdown) or Live (formatted in place, #134); same document and history. */
    mode?: EditorMode;
    onchange: (doc: string) => void;
    /** Where to start: the selection, and the line at the top. Without it: the top of the note. */
    position?: NotePosition | null;
    /** The selection or the first line shown changed, by the user or by the editor. */
    onposition?: (position: NotePosition) => void;
    /** The current find match (-1 for none) and the number of matches, while find is on. */
    onfindresult?: (current: number, total: number) => void;
    /** A `[[wikilink]]` in the Live view was clicked at viewport position `x`, `y`. */
    onwikilink?: (target: string, x: number, y: number) => void;
    /** An image could not be inserted (#325): what to tell the user. */
    onimageerror?: (message: string) => void;
  };
  let { doc, mode = "source", onchange, position = null, onposition, onfindresult, onwikilink, onimageerror }: Props = $props();

  // Links in Live open on a click, and show where they go in the link bar (#137).
  let linkBar: ReturnType<typeof LinkBar>;
  const links = liveLinks((link, x, y) => openLink(link, x, y, onwikilink), {
    show: (el, link, x, y) => linkBar?.show(el, link, x, y),
    hide: () => linkBar?.hide(),
    shown: () => linkBar?.shown() ?? null,
    reset: () => linkBar?.reset(),
  });

  // Links to notes that do not exist look different in Live (#322).
  const missing = missingLinks(api.missingLinks);
  // Pasted, dropped and chosen images go into the vault and are embedded (#325).
  const images: ImageInsertion = {
    store: api.storeImage,
    stored: (name) => vaultImages.stored(name),
    report: (message) => onimageerror?.(message),
  };

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  // The editor's scrolling element, once there is one, for its scrollbar (#243).
  let scroller = $state<HTMLElement>();
  let scrollbarShown = $state(false);

  // The mode's own extensions; switching them keeps the document, selection and undo history.
  const modeConfig = new Compartment();
  const modeExtensions = (m: EditorMode): Extension =>
    m === "live"
      ? [livePreview(), links, missing]
      : [
          highlightActiveLine(),
          markdown({ base: markdownLanguage, codeLanguages: codeLanguage }),
          syntaxHighlighting(sourceHighlight),
          codeHighlighting(),
          EditorView.editorAttributes.of({ class: "cm-source" }),
          sourceTheme,
        ];

  // Spelling (#319), the same in both modes; none while it is off or no language is in use.
  const spellConfig = new Compartment();
  const spellExtensions = (): Extension => (spelling.active.length > 0 ? [spellCheck(spelling.results), spellMenu(openSpellMenu)] : []);

  /** The menu on a misspelled word (#320); `suggestions` is null while they are looked up. */
  type SpellMenu = { word: Misspelled; x: number; y: number; suggestions: string[] | null };
  const MAX_SUGGESTIONS = 5;
  let menu = $state.raw<SpellMenu | null>(null);
  let menuError = $state("");

  function openSpellMenu(word: Misspelled, x: number, y: number) {
    const opened: SpellMenu = { word, x, y, suggestions: null };
    menu = opened;
    menuError = "";
    const answer = (suggestions: string[]) => {
      // Late, when the menu closed or is on another word.
      if (menu === opened) menu = { ...opened, suggestions };
    };
    spelling.suggest(word.word).then((found) => answer(found.slice(0, MAX_SUGGESTIONS)), () => answer([]));
  }

  function spellItems({ word, suggestions }: SpellMenu): MenuItem[] {
    const corrections = (suggestions ?? []).map((text): MenuItem => ({
      label: text,
      icon: "check",
      action: () => {
        if (!view) return;
        correct(view, word, text);
        view.focus();
      },
    }));
    return [
      ...corrections,
      { label: "Add to dictionary", icon: "plus", separated: true, action: () => void addWord(word.word) },
      {
        label: "Ignore until locked",
        icon: "eye",
        action: () => {
          spelling.ignore(word.word);
          view?.focus();
        },
      },
    ];
  }

  async function addWord(word: string) {
    view?.focus();
    try {
      await spelling.add(word);
    } catch (e) {
      menuError = `The word was not added: ${errorMessage(e)}`;
    }
  }

  // The find bar replaces CodeMirror's panel: Ctrl+F and Esc are handled by the note.
  const findKeys = searchKeymap.filter((b) => b.key !== "Mod-f" && b.key !== "Escape");

  /** Reports the current match and the count after each change that can move them. */
  function reportFind(state: EditorState) {
    if (!onfindresult) return;
    const query = getSearchQuery(state);
    if (!query.valid) return onfindresult(-1, 0);
    const { from, to } = state.selection.main;
    let total = 0;
    let current = -1;
    const cursor = query.getCursor(state);
    for (let m = cursor.next(); !m.done; m = cursor.next()) {
      if (m.value.from === from && m.value.to === to) current = total;
      total++;
    }
    onfindresult(current, total);
  }

  let shownMode: EditorMode = untrack(() => mode);

  /** The start of the first line shown: a document offset, which a mode switch or another width keeps. */
  const topLine = (v: EditorView) => v.lineBlockAtHeight(v.scrollDOM.scrollTop).from;

  /**
   * The offset at the top left of what is shown. Within a wrapped paragraph that is the
   * start of the first row shown, not of the paragraph, which can be a screen higher.
   */
  // A few pixels in, so a row that was put at the very top is the one found again.
  const TOP_PROBE_PX = 4;
  function topOffset(v: EditorView): number {
    const box = v.scrollDOM.getBoundingClientRect();
    const content = v.contentDOM.getBoundingClientRect();
    return v.posAtCoords({ x: content.left + 1, y: box.top + TOP_PROBE_PX }, false);
  }

  onMount(() => {
    void spelling.load();
    // Split as the editor does, so offsets are clamped to its length: it counts a CRLF as one.
    const initial = Text.of(untrack(() => doc).split(/\r\n?|\n/));
    let restored = untrack(() => position && clampPosition(position, initial.length));
    // Live starts below the frontmatter, so it opens collapsed. A cursor that was never
    // moved from the start (Source opens there) is not a reason to expand it.
    const untouched = !restored || (restored.anchor === 0 && restored.head === 0);
    const fm = shownMode === "live" && untouched ? frontmatterRange(initial) : null;
    const start = fm ? Math.min(fm.to + 1, initial.length) : 0;
    if (restored && fm) restored = { ...restored, anchor: start, head: start };
    // False until the first layout has put the restored line at the top: a report before
    // that would say the note is at its start.
    let placed = false;
    // Read in the editor's measure phase: its layout can't be read while it updates.
    const report = {
      key: "note-position",
      read: (v: EditorView) => topOffset(v),
      write: (top: number, v: EditorView) => {
        if (!placed || !onposition) return;
        const selection = v.state.selection.main;
        onposition({ anchor: selection.anchor, head: selection.head, top });
      },
    };
    const created = new EditorView({
      parent: host,
      // In the first layout, so the note doesn't jump after it is shown.
      scrollTo: restored ? EditorView.scrollIntoView(restored.top, { y: "start", yMargin: 0 }) : undefined,
      state: EditorState.create({
        doc: initial,
        selection: restored ? EditorSelection.single(restored.anchor, restored.head) : EditorSelection.cursor(start),
        extensions: [
          history(),
          drawSelection(),
          highlightSelectionMatches(),
          EditorView.lineWrapping,
          imageInsertion(images),
          modeConfig.of(modeExtensions(shownMode)),
          editorTheme,
          spellConfig.of(untrack(spellExtensions)),
          search({ top: true, createPanel: () => ({ dom: document.createElement("div") }) }),
          keymap.of([...defaultKeymap, ...historyKeymap, ...findKeys, indentWithTab]),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) {
              onchange(u.state.doc.toString());
              // The word may be elsewhere now, or gone.
              menu = null;
              menuError = "";
            }
            if (u.docChanged || u.selectionSet) u.view.requestMeasure(report);
            if (!searchPanelOpen(u.state)) return;
            const queryChanged = !getSearchQuery(u.state).eq(getSearchQuery(u.startState));
            if (u.docChanged || u.selectionSet || queryChanged || !searchPanelOpen(u.startState)) reportFind(u.state);
          }),
        ],
      }),
    });
    view = created;
    scroller = created.scrollDOM;
    created.requestMeasure({ read: () => null, write: () => void (placed = true) });
    const onscroll = () => created.requestMeasure(report);
    created.scrollDOM.addEventListener("scroll", onscroll, { passive: true });
    return () => {
      created.scrollDOM.removeEventListener("scroll", onscroll);
      created.destroy();
    };
  });

  // The line at the top of the editor, before the layout around it changes with the mode.
  let anchor = 0;
  $effect.pre(() => {
    if (mode !== shownMode && view) untrack(() => (anchor = topLine(view!)));
  });

  // Switches the mode and keeps that line at the top. Only the display changes: no document change.
  $effect(() => {
    const next = mode;
    if (next === shownMode || !view) return;
    shownMode = next;
    untrack(() =>
      view!.dispatch({
        effects: [modeConfig.reconfigure(modeExtensions(next)), EditorView.scrollIntoView(anchor, { y: "start" })],
      }),
    );
  });

  // Follows the settings, the language list when it arrives, and `spelling.recheck()`.
  let spellRevision = untrack(() => spelling.revision);
  $effect(() => {
    if (spelling.revision === spellRevision || !view) return;
    spellRevision = spelling.revision;
    untrack(() => view!.dispatch({ effects: spellConfig.reconfigure(spellExtensions()) }));
  });

  /** Replaces the document with `next` as one undoable change covering only what differs. */
  export function replace(next: string) {
    if (!view) return;
    const current = view.state.doc.toString();
    if (current === next) return;
    let start = 0;
    const max = Math.min(current.length, next.length);
    while (start < max && current[start] === next[start]) start++;
    let endCurrent = current.length;
    let endNext = next.length;
    while (endCurrent > start && endNext > start && current[endCurrent - 1] === next[endNext - 1]) {
      endCurrent--;
      endNext--;
    }
    view.dispatch({ changes: { from: start, to: endCurrent, insert: next.slice(start, endNext) } });
  }

  export function focus() {
    view?.focus();
  }

  /** Stores the image files at `paths` (chosen in the file dialog) and embeds them at the cursor. */
  export function insertImageFiles(paths: readonly string[]) {
    if (!view || !paths.length) return;
    const { from, to } = view.state.selection.main;
    const jobs = paths.map((path) => ({ label: path.split(/[\\/]/).pop() ?? path, store: () => api.storeImageFile(path) }));
    void insertImages(view, from, to, jobs, [], images);
    view.focus();
  }

  /**
   * Searches for `spec`, highlighting every match, or stops searching when it is null. A new
   * query (not a new replacement) selects the first match from the cursor, without focusing.
   */
  export function setFind(spec: FindSpec | null) {
    if (!view) return;
    if (!spec) {
      closeSearchPanel(view);
      return;
    }
    const query = new SearchQuery({
      search: spec.query,
      caseSensitive: spec.caseSensitive,
      wholeWord: spec.wholeWord,
      regexp: spec.regexp,
      literal: true,
      replace: spec.replace,
    });
    const before = getSearchQuery(view.state);
    const wasOpen = searchPanelOpen(view.state);
    if (!wasOpen) openSearchPanel(view);
    view.dispatch({ effects: setSearchQuery.of(query) });
    const sameSearch =
      wasOpen &&
      before.search === query.search &&
      before.caseSensitive === query.caseSensitive &&
      before.wholeWord === query.wholeWord &&
      before.regexp === query.regexp;
    if (sameSearch || !query.valid) return;
    // The first match from the cursor, wrapping to the first in the note.
    const { from } = view.state.selection.main;
    let next = query.getCursor(view.state, from).next();
    if (next.done) next = query.getCursor(view.state).next();
    if (next.done) return;
    const match = next.value;
    view.dispatch({
      selection: EditorSelection.single(match.from, match.to),
      effects: EditorView.scrollIntoView(match.from, { y: "center" }),
      userEvent: "select.search",
    });
  }

  /** Selects the next (`dir` 1) or previous (-1) match, wrapping around. */
  export function findStep(dir: 1 | -1) {
    if (view && searchPanelOpen(view.state)) (dir === 1 ? findNext : findPrevious)(view);
  }

  /** Replaces the current match and moves to the next, or replaces every match. */
  export function replaceMatch(all: boolean) {
    if (view && searchPanelOpen(view.state)) (all ? replaceAll : replaceNext)(view);
  }

  /** The selected text while the editor has focus, if it fits on one line. */
  export function selectedText(): string {
    if (!view?.hasFocus) return "";
    const { from, to } = view.state.selection.main;
    const text = view.state.sliceDoc(from, to);
    return text.length > 200 || text.includes("\n") ? "" : text;
  }
</script>

<div class="editor" data-hush="editor" data-mode={mode} class:with-scrollbar={scrollbarShown} bind:this={host}>
  {#if scroller}<EditorScrollbar {scroller} onshown={(shown) => (scrollbarShown = shown)} />{/if}
</div>
<LinkBar bind:this={linkBar} />
{#if menu && !closing.hidden}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    label="Spelling of {menu.word.word}"
    items={spellItems(menu)}
    note={menu.suggestions === null ? "Looking for suggestions…" : menu.suggestions.length === 0 ? "No suggestions" : ""}
    pending={menu.suggestions === null ? MAX_SUGGESTIONS : 0}
    onclose={(refocus) => {
      menu = null;
      if (refocus) view?.focus();
    }}
  />
{/if}
{#if menuError}<p class="menu-error" role="alert">{menuError}</p>{/if}

<style>
  .editor {
    position: relative;
    height: 100%;
  }

  .menu-error {
    position: absolute;
    right: 16px;
    bottom: 16px;
    margin: 0;
    padding: 6px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--raised);
    color: var(--danger);
    font-size: var(--fs-md);
  }

  /* The editor's own scrollbar takes the place of the native one (#243), which is hidden
     in both browser engines' ways; the text keeps clear of it. */
  .editor :global(.cm-scroller) {
    scrollbar-width: none;
  }

  .editor :global(.cm-scroller::-webkit-scrollbar) {
    display: none;
  }

  .editor.with-scrollbar :global(.cm-scroller) {
    padding-right: var(--scrollbar-size);
  }

  /* Reading mode (#266) centres the text: the same room on the left keeps it in the middle. */
  :global([data-reading]) .editor.with-scrollbar :global(.cm-scroller) {
    padding-left: var(--scrollbar-size);
  }
</style>
