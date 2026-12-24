<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import { api, errorMessage, type NoteMeta, type NoteSummary, type OpenedNote } from "$lib/api";
  import { confirmTrash } from "$lib/confirmTrash";
  import FindBar from "$lib/FindBar.svelte";
  import { findPattern, formatCount, type FindSpec } from "$lib/find";
  import Icon from "$lib/Icon.svelte";
  import type { EditorMode } from "$lib/layout";
  import { IMAGE_EXTENSIONS } from "$lib/imageInsert";
  import { normalizeFolder } from "$lib/markdown";
  import MarkdownEditor from "$lib/MarkdownEditor.svelte";
  import { notePositions, samePosition, startPosition, type NotePosition } from "$lib/notePositions";

  type Props = {
    opened: OpenedNote;
    focusTitle: boolean;
    /** The remembered editor mode, Source or Live, shared across notes. */
    mode: EditorMode;
    onsaved: (summary: NoteSummary, meta: NoteMeta) => void;
    onrenamed: (opened: OpenedNote) => void;
    ondeleted: (id: number) => void;
    /** A `[[wikilink]]` in the Live view was clicked. */
    onwikilink: (target: string, x: number, y: number) => void;
    /** Reading mode (#266): only the title and the text, in a centred column. */
    reading?: boolean;
    ontogglereading?: () => void;
  };
  let {
    opened,
    focusTitle,
    mode = $bindable(),
    onsaved,
    onrenamed,
    ondeleted,
    onwikilink,
    reading = false,
    ontogglereading,
  }: Props = $props();

  const SAVE_DELAY_MS = 500;
  // How long after the last scroll or cursor move the position goes to the vault, so a
  // crash or an idle lock loses little. Not on every move: each is a vault write.
  const POSITION_DELAY_MS = 3000;

  // The parent remounts this component per note, so the initial note is all it needs.
  const initial = untrack(() => opened.note);
  const id = initial.id;

  let body = initial.body;

  // Where the note was left (#242). The session's memory is newer than the vault's copy.
  // A new note can have the id of a note deleted earlier in the session.
  if (untrack(() => focusTitle)) notePositions.forget(id);
  const start = startPosition({
    isNew: untrack(() => focusTitle),
    remembered: notePositions.get(id),
    stored: untrack(() => opened.position),
    length: initial.body.length,
  });
  // The editor's position now. It starts at the restored one, so a position that only the
  // session knew still reaches the vault when the note is left without a move.
  let position: NotePosition | null = start;
  /** What the vault holds for this note, as far as the answers so far tell. */
  let storedPosition: NotePosition | null = untrack(() => opened.position) ?? null;
  let positionTimer: ReturnType<typeof setTimeout> | undefined;

  function onposition(next: NotePosition) {
    if (!notePositions.enabled) return;
    position = next;
    notePositions.set(id, next);
    clearTimeout(positionTimer);
    positionTimer = setTimeout(() => void storePosition(), POSITION_DELAY_MS);
  }

  /** Writes the position to the vault if it moved. Never throws: after an idle lock the vault is closed. */
  async function storePosition(): Promise<void> {
    clearTimeout(positionTimer);
    const next = position;
    if (!next || !notePositions.enabled || samePosition(next, storedPosition)) return;
    try {
      await api.setNotePosition(id, next);
      storedPosition = next;
    } catch {
      // Tried again at the next move or when the note is left.
    }
  }
  let savedBody = initial.body;
  let title = $state(initial.title);
  let folder = $state(initial.folder);
  let committed = { title: initial.title, folder: initial.folder };
  // Live is editable, so a new note opens in the remembered mode too.
  const live = $derived(mode === "live");
  const mac = /Mac/.test(navigator.userAgent);
  const toggleKey = mac ? "⌘E" : "Ctrl+E";
  const readingKey = mac ? "⇧⌘F" : "Ctrl+Shift+F";
  let status = $state<"saved" | "pending" | "saving" | "failed">("saved");
  let error = $state("");
  // Images that were not inserted (#325). Apart from `error`, which a saved note clears.
  let imageError = $state("");
  let editor = $state<ReturnType<typeof MarkdownEditor>>();
  let titleInput = $state<HTMLInputElement>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let saving: Promise<void> = Promise.resolve();

  // Find in note. The bar drives the editor's search in both modes.
  let findOpen = $state(false);
  let replacing = $state(false);
  let find = $state<FindSpec>({ query: "", caseSensitive: false, wholeWord: false, regexp: false, replace: "" });
  let findResult = $state({ current: -1, total: 0 });
  let findBar = $state<ReturnType<typeof FindBar>>();
  let returnFocus: HTMLElement | null = null;

  /** The query while there is one to show; a fresh object, so the editor sees every change. */
  const activeFind = $derived(findOpen && find.query ? { ...find } : null);
  const findCount = $derived.by(() => {
    if (!activeFind) return "";
    if (activeFind.regexp && !findPattern(activeFind.query, activeFind)) return "Invalid pattern";
    return formatCount(findResult.current, findResult.total);
  });

  $effect(() => {
    const spec = activeFind;
    untrack(() => editor?.setFind(spec));
    if (!spec) untrack(() => (findResult = { current: -1, total: 0 }));
  });

  /** "Insert image…": the system file dialog, then the chosen files into the vault and the note (#325). */
  async function insertImage() {
    try {
      const paths = await open({ multiple: true, filters: [{ name: "Images", extensions: [...IMAGE_EXTENSIONS] }] });
      if (paths?.length) editor?.insertImageFiles(paths);
    } catch (e) {
      imageError = errorMessage(e);
    }
  }

  /** Opens the find bar, prefilled with the selected text; `replace` opens the replace row too. */
  export async function openFind(replace = false) {
    const selected = editor?.selectedText() || "";
    if (!findOpen) returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (selected && !selected.includes("\n")) find.query = selected;
    findOpen = true;
    if (replace) replacing = true;
    await tick();
    await findBar?.focus(replace ? "replace" : "find");
  }

  /** Closes the find bar, clears the highlights and gives focus back to where it was. */
  function closeFind() {
    findOpen = false;
    replacing = false;
    const target = returnFocus;
    returnFocus = null;
    if (target?.isConnected && target.offsetParent !== null) target.focus();
    else editor?.focus();
  }

  function findStep(dir: 1 | -1) {
    if (activeFind) editor?.findStep(dir);
  }

  function editorFindResult(current: number, total: number) {
    findResult = { current, total };
  }

  // F3 anywhere in the note, and Esc in its editor, while the bar is open (the bar's own fields
  // handle Esc themselves; the title and folder fields keep theirs).
  function findKeys(e: KeyboardEvent & { currentTarget: HTMLElement }) {
    if (!findOpen) return;
    if (e.key === "F3") {
      e.preventDefault();
      e.stopPropagation();
      findStep(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape" && (e.target as Element).closest(".editor")) {
      e.preventDefault();
      e.stopPropagation();
      closeFind();
    }
  }

  // The folder field is as wide as its path (the font is monospaced, so `ch` fits it),
  // and only clipped when the toolbar has no room for all of it (#316).
  const folderWidth = $derived(`${Math.max(folder.length, "No folder".length) + 1}ch`);

  const statusText = $derived(
    { saved: "Saved", pending: "Edited", saving: "Saving…", failed: "Not saved" }[status],
  );

  onMount(() => {
    if (untrack(() => focusTitle)) titleInput?.select();
    else editor?.focus();
    return () => {
      clearTimeout(timer);
      // Leaving the note. Usually `flush` has stored it already.
      void storePosition();
    };
  });

  function onchange(doc: string) {
    // What was said about an image stays until the next edit; an insertion reports after its own.
    imageError = "";
    body = doc;
    if (body === savedBody) return;
    status = "pending";
    clearTimeout(timer);
    timer = setTimeout(() => void flush(), SAVE_DELAY_MS);
  }

  /** Saves pending edits now. Never throws; a failure is shown in the editor. */
  export async function flush(): Promise<void> {
    clearTimeout(timer);
    await saving;
    if (body !== savedBody) await save();
    // After the text, which matters more when a close gives little time. A lock or a close
    // follows a flush, so the vault is still open here.
    await storePosition();
  }

  async function save(): Promise<void> {
    const toSave = body;
    status = "saving";
    saving = api.saveNote(id, toSave).then(
      (saved) => {
        savedBody = toSave;
        status = body === toSave ? "saved" : "pending";
        error = "";
        onsaved(saved.summary, saved.meta);
      },
      (e) => {
        status = "failed";
        error = errorMessage(e);
      },
    );
    await saving;
  }

  /** Whether there are edits that aren't saved, e.g. after `flush` failed. */
  export function unsaved(): boolean {
    return body !== savedBody;
  }

  /** Sets a frontmatter field through the editor, so the change is undoable and autosaved. */
  export async function setField(key: string, values: string[]) {
    try {
      editor?.replace(await api.editFrontmatter(body, key, values));
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function commitName() {
    if (title.trim() === committed.title && normalizeFolder(folder) === committed.folder) {
      ({ title, folder } = committed);
      return;
    }
    await flush();
    try {
      const fresh = await api.renameNote(id, folder, title);
      committed = { title: fresh.note.title, folder: fresh.note.folder };
      ({ title, folder } = committed);
      // Renaming may rewrite this note's own links.
      if (fresh.note.body !== body) {
        savedBody = fresh.note.body;
        editor?.replace(fresh.note.body);
      }
      error = "";
      onrenamed(fresh);
    } catch (e) {
      error = errorMessage(e);
      ({ title, folder } = committed);
    }
  }

  function setMode(next: EditorMode) {
    mode = next;
  }

  /** Switches between Source and Live (Ctrl+E). */
  export function toggleMode() {
    setMode(live ? "source" : "live");
  }

  let menuOpen = $state(false);

  function closeMenuOnLeave(e: FocusEvent & { currentTarget: HTMLElement }) {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) menuOpen = false;
  }

  function nameKeydown(e: KeyboardEvent & { currentTarget: HTMLInputElement }) {
    if (e.key === "Enter") {
      e.currentTarget.blur();
    } else if (e.key === "Escape") {
      ({ title, folder } = committed);
      e.currentTarget.blur();
    }
  }

  /** Moves the note to the trash, asking first unless that is turned off in Settings. */
  async function remove() {
    menuOpen = false;
    if (!(await confirmTrash(1, committed.title))) return;
    clearTimeout(timer);
    await saving;
    try {
      await api.trashNote(id);
      ondeleted(id);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  /** Deletes the note for good, skipping the trash. */
  async function removeForever() {
    menuOpen = false;
    const confirmed = await ask(`Delete “${committed.title}” forever? It won't go to the trash. This cannot be undone.`, {
      title: "Delete forever",
      kind: "warning",
      okLabel: "Delete forever",
      cancelLabel: "Cancel",
    });
    if (!confirmed) return;
    clearTimeout(timer);
    await saving;
    try {
      await api.deleteNote(id);
      ondeleted(id);
    } catch (e) {
      error = errorMessage(e);
    }
  }
</script>

<section class="note" class:reading class:live data-reading={reading || undefined} data-hush="note" onkeydowncapture={findKeys}>
  <header data-hush="note-header">
    <!-- In reading mode the toolbar is hidden, except a failed save, which must stay visible. -->
    <div class="toolbar" class:failed={status === "failed"}>
      <label class="folder">
        <Icon name="folder" size={14} />
        <span class="visually-hidden">Folder</span>
        <input
          placeholder="No folder"
          spellcheck="false"
          style:width={folderWidth}
          bind:value={folder}
          onblur={commitName}
          onkeydown={nameKeydown}
        />
      </label>
      <div class="spacer"></div>
      <span class="status" class:failed={status === "failed"} role="status">
        {#if status === "saved"}<Icon name="check" size={14} strokeWidth={2} />{/if}
        {statusText}
      </span>
      <div data-hush="tabs" class="segmented" role="group" aria-label="Editor view">
        <button aria-pressed={!live} title="Edit the Markdown source ({toggleKey})" onclick={() => setMode("source")}>
          <Icon name="code" size={14} />
          Source
        </button>
        <button aria-pressed={live} title="Edit the formatted note ({toggleKey})" onclick={() => setMode("live")}>
          <Icon name="eye" size={14} />
          Live
        </button>
      </div>
      <button class="ghost icon" aria-label="Insert image" title="Insert image…" onclick={insertImage}>
        <Icon name="image" />
      </button>
      {#if ontogglereading}
        <button
          class="ghost icon"
          aria-label="Reading mode"
          aria-pressed={reading}
          title="Reading mode ({readingKey})"
          onclick={ontogglereading}
        >
          <Icon name="book" />
        </button>
      {/if}
      <div class="menu" onfocusout={closeMenuOnLeave}>
        <button
          class="ghost icon"
          aria-label="More actions"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          onclick={() => (menuOpen = !menuOpen)}
        >
          <Icon name="more" strokeWidth={2.5} />
        </button>
        {#if menuOpen}
          <div class="popover" role="menu" tabindex="-1" onkeydown={(e) => e.key === "Escape" && (menuOpen = false)}>
            <button role="menuitem" class="ghost" onclick={remove}>
              <Icon name="trash" />
              Move to trash
            </button>
            <button role="menuitem" class="ghost danger" onclick={removeForever}>
              <Icon name="close" />
              Delete forever
            </button>
          </div>
        {/if}
      </div>
    </div>
    <input
      class="title"
      aria-label="Title"
      bind:this={titleInput}
      bind:value={title}
      onblur={commitName}
      onkeydown={nameKeydown}
    />
  </header>

  {#if findOpen}
    <FindBar
      bind:this={findBar}
      bind:spec={find}
      bind:replacing
      count={findCount}
      onstep={findStep}
      onreplace={(all) => editor?.replaceMatch(all)}
      onclose={closeFind}
    />
  {/if}

  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if imageError}<p class="error" role="alert">{imageError}</p>{/if}

  <div class="editor">
    <MarkdownEditor
      bind:this={editor}
      doc={initial.body}
      {mode}
      {onchange}
      position={start}
      {onposition}
      onfindresult={editorFindResult}
      {onwikilink}
      onimageerror={(message) => (imageError = message)}
    />
  </div>
</section>

<style>
  .note {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  header {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 14px 24px 12px;
    border-bottom: 1px solid var(--border);
  }

  /* The folder field counts as 160 px when the line is laid out, so a long path is clipped
     before the controls move to a second line; they only wrap when not even that fits. Then
     it grows up to the width of its path, taking the free space before the spacer does (#316). */
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
  }

  .toolbar > :not(.folder, .spacer) {
    flex: none;
  }

  .folder {
    flex: 1000 1 160px;
    min-width: 0;
    max-width: max-content;
    flex-direction: row;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 8px;
    border-radius: var(--radius-md);
    background: var(--panel);
    color: var(--muted);
  }

  .folder input {
    flex: 0 1 auto;
    min-width: 0;
    min-height: 0;
    text-overflow: ellipsis;
    padding: 0;
    border: none;
    outline: none;
    background: transparent;
    color: var(--text-2);
    font-family: var(--mono);
    font-size: var(--fs-sm);
  }

  .folder:focus-within {
    box-shadow: 0 0 0 2px var(--accent);
  }

  .spacer {
    flex: 1;
  }

  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--muted);
  }

  .status.failed {
    color: var(--danger);
  }

  .menu {
    position: relative;
  }

  .popover {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 10;
    display: flex;
    flex-direction: column;
    min-width: 180px;
    padding: 6px;
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: var(--raised);
    box-shadow: var(--shadow);
  }

  .popover button {
    justify-content: flex-start;
    color: var(--text);
    font-size: var(--fs-md);
  }

  .popover button.danger {
    color: var(--danger);
  }

  .title {
    min-height: 0;
    padding: 0;
    border: none;
    outline: none;
    background: transparent;
    font-size: var(--fs-4xl);
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .error {
    padding: 8px 24px;
  }

  /* Reading mode (#266): the title above the text's column, which editorTheme.ts centres
     and caps at --reading-width. */
  .reading header {
    width: 100%;
    max-width: var(--reading-width);
    margin: 0 auto;
    border-bottom: none;
    /* `ch` is measured in the editor's font, so the title lines up with the text. */
    font-family: var(--mono);
    font-size: var(--editor-source-size);
  }

  .reading.live header {
    font-family: var(--serif);
    font-size: var(--editor-live-size);
  }

  .reading header > * {
    font-family: var(--sans);
  }

  .reading .error {
    text-align: center;
  }

  .reading .toolbar:not(.failed),
  .reading .toolbar > :not(.status) {
    display: none;
  }

  /* One editor for both modes, reconfigured on a switch, so its undo history survives toggling. */
  .editor {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
</style>
