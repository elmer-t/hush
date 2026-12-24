<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import {
    api,
    CLOSE_EVENT,
    errorMessage,
    type MetadataEdit,
    type MetadataEditReport,
    type NoteMeta,
    type NoteSummary,
    type DetailsSection,
    type OpenedNote,
    type VaultInfo,
  } from "$lib/api";
  import { confirmFolderTrash, confirmTrash } from "$lib/confirmTrash";
  import { findNote, rebase } from "$lib/explorer.svelte";
  import { invalidateMissingLinks } from "$lib/missingLinks";
  import { model, watchModel } from "$lib/modelStatus.svelte";
  import Activity from "$lib/Activity.svelte";
  import Icon from "$lib/Icon.svelte";
  import GraphView from "$lib/GraphView.svelte";
  import Import from "$lib/Import.svelte";
  import LinkPanels from "$lib/LinkPanels.svelte";
  import MetadataPanel from "$lib/MetadataPanel.svelte";
  import NoteEditor from "$lib/NoteEditor.svelte";
  import NoteInternals from "$lib/NoteInternals.svelte";
  import {
    ABOVE_ACTIVITY_MIN,
    ACTIVITY,
    EDITOR_MIN,
    fitHeight,
    fitWidths,
    isBoolean,
    KEYS,
    LEFT,
    loadEditorMode,
    loadStored,
    loadWidth,
    oneOf,
    RIGHT,
    saveStored,
    saveWidth,
    type Column,
  } from "$lib/layout";
  import {
    canGo,
    current,
    emptyHistory,
    moveTo,
    push,
    replace,
    step,
    type NavEntry,
  } from "$lib/navHistory";
  import { flushGraphSettings, persistGraphSettings, restoreGraphScope } from "$lib/graph/settings.svelte";
  import RelatedNotes from "$lib/RelatedNotes.svelte";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import ResizeHandle from "$lib/ResizeHandle.svelte";
  import { isReadingKey, leavesReadingOnEscape, ReadingMode } from "$lib/readingMode.svelte";
  import Settings from "$lib/Settings.svelte";
  import { opening, shownTimings, startup } from "$lib/startup";
  import { closing } from "$lib/closing.svelte";
  import { notePositions } from "$lib/notePositions";
  import Sidebar from "$lib/Sidebar.svelte";
  import Trash from "$lib/Trash.svelte";
  import VaultIcon from "$lib/VaultIcon.svelte";

  let { vault }: { vault: VaultInfo } = $props();
  // The last opened note goes to the vault before the other startup commands of the
  // workspace and its panels, which mount after this line (#307).
  startup.hold();
  // Set until the last opened note has been read: the editor area says it is loading.
  let firstLoad = $state(true);
  // The vault's icon, changed from Settings. Component state only: locking reloads the
  // page, and nothing of it is kept outside the vault (#241).
  // svelte-ignore state_referenced_locally (the workspace is mounted once per unlock)
  let vaultIcon = $state(vault.icon);

  // Auto-lock is enforced by the backend; activity is reported at most this often.
  const TOUCH_INTERVAL_MS = 15_000;
  // How often the "Locks in" countdown is redrawn.
  const COUNTDOWN_TICK_MS = 15_000;

  // The layout is read from device storage here, so the first render already has it.
  // Settings, Import and Trash are never reopened: only the note or graph view is stored.
  let view = $state<"note" | "graph" | "settings" | "import" | "trash">(
    loadStored(KEYS.view, "note", oneOf("note", "graph")),
  );
  // The views with the details panel beside them.
  const details = $derived(view === "note" || view === "graph");
  // The import view stays mounted once opened, so a running import keeps its progress.
  let importOpened = $state(false);
  let showLeft = $state(loadStored(KEYS.showLeft, true, isBoolean));
  let showRight = $state(loadStored(KEYS.showRight, true, isBoolean));
  // Details panel sections the user collapsed; stored in the vault.
  let collapsed = $state<DetailsSection[]>([]);
  // Bumped when the open note was saved or other notes changed, so the links panels and
  // the related notes' reasons are read again.
  // Where notes come or go, or change name or folder, `invalidateMissingLinks()` goes with
  // it: the open note's links to them are looked up again (#322).
  let linksRevision = $state(0);
  // The chooser a clicked ambiguous or unresolved link opens.
  let linkMenu = $state<{ x: number; y: number; label: string; items: MenuItem[] } | null>(null);
  let showInternals = $state(loadStored(KEYS.showInternals, false, isBoolean));
  // The Activity panel, toggled from the sidebar footer and with Ctrl+J.
  let showActivity = $state(loadStored(KEYS.showActivity, false, isBoolean));
  // Reading mode (#266) hides the panels on top of the flags above, which it never
  // changes, so turning it off shows exactly what was there and nothing stored moves.
  const reading = new ReadingMode();
  let opened = $state<OpenedNote | null>(null);
  // Set while the open note is read again on the way back to it (#251): the view has
  // changed already, and the editor waits for the note. `noteLoad` numbers the reads, so
  // one that was overtaken (another note opened meanwhile) is dropped.
  let reloading = $state(false);
  let noteLoad = 0;
  let summary = $state<NoteSummary | null>(null);
  let meta = $state<NoteMeta | null>(null);
  let focusTitle = $state(false);
  // The editor mode, shared across notes.
  let editorMode = $state(loadEditorMode());
  let error = $state("");
  let editor = $state<ReturnType<typeof NoteEditor>>();
  let sidebar = $state<ReturnType<typeof Sidebar>>();
  let trashCount = $state(0);
  // When activity was last reported; the backend's idle timer restarts then. Unlocking counts.
  let lastTouch = $state(Date.now());
  let now = $state(Date.now());
  let autoLockMinutes = $state<number | null>(null);

  // Side column widths as stored, and as shown: a window too narrow for both and the
  // editor shrinks them for display without changing what is stored.
  let leftWidth = $state(loadWidth(LEFT));
  let rightWidth = $state(loadWidth(RIGHT));
  let windowWidth = $state(window.innerWidth);
  const leftShown = $derived(showLeft);
  const rightShown = $derived(details && showRight);
  const fitted = $derived(
    fitWidths(windowWidth, leftShown ? leftWidth : null, rightShown ? rightWidth : null),
  );
  const leftColumn = $derived(leftShown ? fitted.left : 0);
  const rightColumn = $derived(rightShown ? fitted.right : 0);
  /** How wide a column may be dragged: its maximum, but never into the editor's minimum. */
  const maxWidth = (column: Column, other: number) =>
    Math.max(column.min, Math.min(column.max, windowWidth - EDITOR_MIN - other));

  function resetWidth(column: Column) {
    if (column === LEFT) leftWidth = LEFT.default;
    else rightWidth = RIGHT.default;
    saveWidth(column, column.default);
  }

  // The Activity panel's height, stored and shown, the same way as the column widths.
  let activityHeight = $state(loadWidth(ACTIVITY));
  let windowHeight = $state(window.innerHeight);
  const activityRow = $derived(fitHeight(windowHeight, activityHeight));
  const activityMax = $derived(Math.max(ACTIVITY.min, Math.min(ACTIVITY.max, windowHeight - ABOVE_ACTIVITY_MIN)));

  // Set while Settings compacts the vault, which holds off auto-lock.
  let compacting = $state(false);
  const locksIn = $derived(
    autoLockMinutes === null || compacting
      ? null
      : Math.max(1, Math.ceil((autoLockMinutes * 60_000 - (now - lastTouch)) / 60_000)),
  );

  // Each layout change is stored when it happens, so auto-lock or a crash loses nothing.
  $effect(() => saveStored(KEYS.editorMode, editorMode));
  $effect(() => saveStored(KEYS.showLeft, showLeft));
  $effect(() => saveStored(KEYS.showRight, showRight));
  $effect(() => saveStored(KEYS.showInternals, showInternals));
  $effect(() => saveStored(KEYS.showActivity, showActivity));
  $effect(() => {
    if (view === "note" || view === "graph") saveStored(KEYS.view, view);
  });
  // A note opened by link or back/forward keeps reading mode; another view or no note ends it.
  $effect(() => reading.follow(view, opened !== null || reloading));
  persistGraphSettings();

  // Back/forward history, browser-style. In memory only, and cleared on lock.
  let nav = $state.raw(emptyHistory());
  // Notes found trashed or deleted since they were visited; back/forward skips them.
  let gone = $state.raw(new Set<number>());
  // Recording starts once the restored layout is in place, so that is the first entry.
  let navReady = false;
  let navBusy = false;
  const navValid = (entry: NavEntry) => entry.noteId === null || !gone.has(entry.noteId);
  const canBack = $derived(canGo(nav, -1, navValid));
  const canForward = $derived(canGo(nav, 1, navValid));
  // Alt+Left/Right is word movement on macOS; Cmd+[ and Cmd+] are its back and forward.
  const isMac = /Mac/.test(navigator.userAgent);

  const navEntry = (): NavEntry => ({
    view,
    noteId: view === "note" || view === "graph" ? (opened?.note.id ?? null) : null,
  });

  // Every change of the view or the open note is a step; going back or forward moves
  // the position first, so the step it makes is already the current entry.
  $effect(() => {
    const entry = navEntry();
    untrack(() => {
      if (!navReady) return;
      const at = current(nav);
      // The open note being trashed or deleted closes it in place: that isn't a step.
      const closed = entry.noteId === null && at !== null && at.noteId !== null && at.view === entry.view;
      nav = closed ? replace(nav, entry) : push(nav, entry);
    });
  });

  /** Goes back (-1) or forward (1), skipping notes that were trashed or deleted since. */
  async function navigate(direction: -1 | 1) {
    if (navBusy) return;
    navBusy = true;
    try {
      // Leaving the note unmounts the editor, which would drop an unsaved edit.
      await editor?.flush();
      for (let found = step(nav, direction, navValid); found; found = step(nav, direction, navValid)) {
        if (await showEntry(found.entry, found.index)) return;
        gone = new Set(gone).add(found.entry.noteId!);
      }
    } finally {
      navBusy = false;
    }
  }

  /** Shows history entry `index`; false if its note can't be opened any more. */
  async function showEntry(entry: NavEntry, index: number): Promise<boolean> {
    const leavingSettings = view === "settings" && entry.view !== "settings";
    if (entry.view === "note" && entry.noteId !== null && entry.noteId === opened?.note.id && !details) {
      // Back to the open note from Settings, Import or Trash: at once, as the buttons do (#251).
      nav = moveTo(nav, index);
      // Not awaited: going further back or forward doesn't wait for the note either.
      void showNote();
      if (leavingSettings) {
        void loadAutoLock();
        void sidebar?.refreshRecent();
      }
      return true;
    }
    if (entry.noteId !== null) {
      let note: OpenedNote;
      try {
        // Opening counts as an open, as with any other way of reaching the note.
        note = await api.openNote(entry.noteId);
      } catch {
        return false;
      }
      // In the same synchronous block as the change, so the recording effect sees the
      // new position and adds nothing.
      nav = moveTo(nav, index);
      show(note, false, true);
    } else {
      nav = moveTo(nav, index);
      if (entry.view === "note" || entry.view === "graph") opened = summary = meta = null;
    }
    view = entry.view;
    if (entry.view === "import") importOpened = true;
    // The auto-lock time and the recently opened count may have been changed there.
    if (leavingSettings) {
      void loadAutoLock();
      void sidebar?.refreshRecent();
    }
    return true;
  }

  function isSideButton(e: MouseEvent) {
    return e.button === 3 || e.button === 4;
  }

  // The webview runs its own history navigation on the side buttons; it must not.
  function suppressSideButton(e: MouseEvent) {
    if (isSideButton(e)) e.preventDefault();
  }

  // Once per press, on release.
  function onmouseup(e: MouseEvent) {
    if (!isSideButton(e)) return;
    e.preventDefault();
    void navigate(e.button === 3 ? -1 : 1);
  }

  onMount(() => {
    void restoreLastOpened().then(() => {
      navReady = true;
      nav = push(emptyHistory(), navEntry());
    });
    void restoreGraphScope();
    // The backend holds the window open briefly so pending edits can be saved.
    // The notes are hidden before the save starts (#306).
    const unlisten = listen(CLOSE_EVENT, () =>
      closing.close({ flush: async () => editor?.flush(), exit: (frontend) => api.exitApp(frontend) }),
    );
    const ticker = setInterval(() => (now = Date.now()), COUNTDOWN_TICK_MS);
    watchModel();
    model.open = () => void openModelSettings();
    void loadAutoLock();
    void loadTrashCount();
    // "Reopen notes where you left off" (#242); the vault already leaves the positions out when it is off.
    void api.restorePosition().then((on) => notePositions.setEnabled(on), () => {});
    void api
      .collapsedSections()
      .then((sections) => (collapsed = sections))
      .catch(() => {});
    return () => {
      clearInterval(ticker);
      void unlisten.then((stop) => stop());
    };
  });

  /** Reopens the note that was open when the app was last left, unless one was opened since. */
  async function restoreLastOpened() {
    let note: OpenedNote | null = null;
    try {
      note = await api.lastOpenedNote();
    } catch {
      // No note to show; the workspace works without it.
    } finally {
      startup.release();
    }
    const noteAt = performance.now();
    if (note && !opened) show(note, false, true);
    firstLoad = false;
    void reportShown(noteAt, note !== null);
  }

  /** Records how long opening the vault took, once the first note is painted (#307). */
  async function reportShown(noteAt: number, note: boolean) {
    await tick();
    // The frame after the next one has painted the note.
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    const timings = shownTimings(opening, noteAt, performance.now(), note);
    opening.clickedAt = opening.openedAt = null;
    if (timings) void api.vaultShown(timings).catch(() => {});
  }

  async function loadAutoLock() {
    autoLockMinutes = await api.autoLockMinutes().catch(() => null);
  }

  async function loadTrashCount() {
    trashCount = await api.trashCount().catch(() => trashCount);
  }

  function activity() {
    const at = Date.now();
    if (at - lastTouch < TOUCH_INTERVAL_MS) return;
    lastTouch = now = at;
    void api.touch();
  }

  // Capture phase, so shortcuts win over the editor's own (CodeMirror binds Ctrl+L).
  function onkeydown(e: KeyboardEvent) {
    activity();
    // The vault is held until compacting ends: no shortcut could reach it meanwhile.
    if (compacting) return;
    const arrows = !isMac && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey;
    const brackets = isMac && e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
    const back = (arrows && e.key === "ArrowLeft") || (brackets && e.key === "[");
    const forward = (arrows && e.key === "ArrowRight") || (brackets && e.key === "]");
    if (back || forward) {
      e.preventDefault();
      e.stopPropagation();
      void navigate(back ? -1 : 1);
      return;
    }
    // Find in the open note: Ctrl+F; with replace, Ctrl+H (Cmd+Alt+F on a Mac, where Cmd+H hides the app).
    const mod = (isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.shiftKey;
    const f = e.code === "KeyF" || e.key.toLowerCase() === "f";
    const findKey = mod && !e.altKey && f;
    const replaceKey = mod && (isMac ? e.altKey && f : !e.altKey && e.key.toLowerCase() === "h");
    if ((findKey || replaceKey) && view === "note" && editor) {
      e.preventDefault();
      e.stopPropagation();
      void editor.openFind(replaceKey);
      return;
    }
    // Reading mode: Ctrl+Shift+F (Cmd+Shift+F on a Mac). Before the Shift check below.
    if (isReadingKey(e, isMac)) {
      e.preventDefault();
      e.stopPropagation();
      toggleReading();
      return;
    }
    // Source / Live: Ctrl+E (Cmd+E on a Mac, where Ctrl+E is the end of the line).
    if (mod && !e.altKey && (e.code === "KeyE" || e.key.toLowerCase() === "e") && view === "note" && editor) {
      e.preventDefault();
      e.stopPropagation();
      editor.toggleMode();
      return;
    }
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
    const key = e.key.toLowerCase();
    if (key === "l") {
      e.preventDefault();
      e.stopPropagation();
      void lock();
    } else if (key === "n") {
      e.preventDefault();
      e.stopPropagation();
      void create(sidebar?.currentFolder() ?? "");
    } else if (key === "k") {
      e.preventDefault();
      e.stopPropagation();
      void focusSearch();
    } else if (key === "j") {
      e.preventDefault();
      e.stopPropagation();
      // Reading mode hides the panel: showing it ends reading mode, so the stored flag never
      // changes for a panel nobody can see.
      reading.off();
      showActivity = !showActivity;
    }
  }

  /** Does nothing outside the note view or without a note. */
  function toggleReading() {
    reading.toggle(view, opened !== null && !reloading);
  }

  async function focusSearch() {
    // The search field is in the sidebar, which reading mode hides.
    reading.off();
    showLeft = true;
    await tick();
    sidebar?.focusSearch();
  }

  async function toggleView(next: "graph" | "settings" | "import" | "trash") {
    // Leaving the note unmounts the editor, which would drop an unsaved edit.
    await editor?.flush();
    // The auto-lock time and the recently opened count may have been changed there.
    const leavingSettings = view === "settings";
    if (leavingSettings) void loadAutoLock();
    if (view === next) await showNote();
    else view = next;
    // After showNote, whose reopen may have recorded the note.
    if (leavingSettings) void sidebar?.refreshRecent();
    if (next === "import") importOpened = true;
  }

  /** Settings, scrolled to the Model section (from a "why is this off" link). */
  /** The backend counts a compaction as activity until it ends, so the countdown restarts then. */
  function compactingChanged(running: boolean) {
    compacting = running;
    if (!running) lastTouch = now = Date.now();
  }

  async function openStorageSettings() {
    if (view !== "settings") await toggleView("settings");
    await tick();
    document.getElementById("settings-storage")?.scrollIntoView({ block: "start" });
  }

  async function openModelSettings() {
    if (view !== "settings") await toggleView("settings");
    await tick();
    document.getElementById("model-settings")?.scrollIntoView({ block: "start" });
  }

  /**
   * Back to the note view, at once: leaving Settings, Import or Trash never waits for the
   * vault, which a long query can hold (#251). The editor does wait. It remounts from
   * `opened`, which autosaves don't update, so the open note is read again first:
   * otherwise the editor would show the text from when it was opened, and its next
   * autosave would write that back. Until the note arrives `reloading` keeps the editor
   * unmounted.
   */
  async function showNote() {
    view = "note";
    if (!opened) return;
    const id = opened.note.id;
    const load = ++noteLoad;
    reloading = true;
    // The note can be trashed or closed while it is read: then there is nothing to show.
    const still = () => opened?.note.id === id;
    try {
      const fresh = await api.reloadNote(id);
      if (load !== noteLoad) return;
      if (still()) {
        opened = fresh;
        summary = fresh.note;
        meta = fresh.meta;
      }
    } catch (e) {
      if (load !== noteLoad) return;
      if (still()) opened = summary = meta = null;
      error = errorMessage(e);
    }
    reloading = false;
  }

  /** The views Esc leaves, back to the note, as their button does when clicked again. */
  const closesOnEscape = () => view === "settings" || view === "import" || view === "trash";

  // Bubble phase and last: whatever else uses Esc gets it first. A menu stops the event;
  // a field being edited and a dialog keep it.
  function onescape(e: KeyboardEvent) {
    if (reading.on && leavesReadingOnEscape(e)) {
      e.preventDefault();
      reading.off();
      return;
    }
    if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return;
    if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
    // Settings is modal while it compacts.
    if (!closesOnEscape() || compacting) return;
    const target = e.target instanceof Element ? e.target : null;
    if (target?.closest("input, textarea, select, [contenteditable], dialog, [role=menu]")) return;
    e.preventDefault();
    const next = view as "settings" | "import" | "trash";
    void toggleView(next);
  }

  const isOpen = (section: DetailsSection) => !collapsed.includes(section);

  function toggleSection(section: DetailsSection, open: boolean) {
    collapsed = open ? collapsed.filter((s) => s !== section) : [...collapsed.filter((s) => s !== section), section];
    api.setSectionCollapsed(section, !open).catch((e) => (error = errorMessage(e)));
  }

  /**
   * Follows a `[[link]]`: opens the note it names; for an ambiguous link, a menu at the
   * click to pick one; for an unresolved one, a menu offering to create it.
   */
  async function followLink(target: string, x: number, y: number) {
    let link;
    try {
      link = await api.resolveLink(target);
    } catch (e) {
      error = errorMessage(e);
      return;
    }
    if (link.resolution.kind === "unique") {
      await select(link.resolution.ids);
    } else if (link.resolution.kind === "ambiguous") {
      linkMenu = {
        x,
        y,
        label: `Notes matching ${target}`,
        items: link.notes.map((n) => ({
          label: n.folder ? `${n.folder}/${n.title}` : n.title,
          icon: "note",
          action: () => void select(n.id),
        })),
      };
    } else {
      linkMenu = {
        x,
        y,
        label: `No note ${target}`,
        items: [{ label: `Create “${link.target}”`, icon: "plus", action: () => void createLinked(link.target) }],
      };
    }
  }

  async function createLinked(target: string) {
    await editor?.flush();
    try {
      const note = await api.createLinkedNote(target);
      await sidebar?.refresh([note.note.folder]);
      show(note, false);
      linksRevision++;
      invalidateMissingLinks();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function lock() {
    // Lock reloads the page today, which clears it too; this keeps it so if that changes.
    nav = emptyHistory();
    gone = new Set();
    // Hides the notes at once, then saves and locks, saying what it waits for (#306).
    await closing.lock({
      stop: () => api.stopForLock(),
      flush: async () => editor?.flush(),
      flushGraph: flushGraphSettings,
      lock: (frontend) => api.lockVault(frontend),
    });
  }

  /** Makes `note` the open note; `stay` keeps the graph view instead of showing the editor. */
  function show(note: OpenedNote, isNew: boolean, stay = false) {
    // A read of the note that was open is overtaken.
    noteLoad++;
    reloading = false;
    opened = note;
    summary = note.note;
    meta = note.meta;
    focusTitle = isNew;
    if (!stay) view = "note";
    error = "";
  }

  /** A note clicked in the graph: it becomes the open note and the graph follows it. */
  async function openFromGraph(id: number) {
    if (opened?.note.id === id) return;
    try {
      show(await api.openNote(id), false, true);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function select(id: number) {
    if (opened?.note.id === id) {
      // The open note, from another view: the view changes at once (#251).
      if (view !== "note") await showNote();
      return;
    }
    await editor?.flush();
    try {
      show(await api.openNote(id), false);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function create(folder: string) {
    await editor?.flush();
    try {
      const note = await api.createNote(folder);
      invalidateMissingLinks();
      await sidebar?.refresh([note.note.folder]);
      show(note, true);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  function saved(s: NoteSummary, m: NoteMeta) {
    if (summary?.id === s.id) {
      summary = s;
      meta = m;
      linksRevision++;
    }
    sidebar?.noteSaved(s);
  }

  async function renamed(fresh: OpenedNote) {
    // A move changes both the old and the new folder.
    const changed = [fresh.note.folder];
    linksRevision++;
    invalidateMissingLinks();
    if (summary?.id === fresh.note.id) {
      changed.push(summary.folder);
      summary = fresh.note;
      meta = fresh.meta;
    }
    await sidebar?.refresh(changed);
  }

  async function restored(note: OpenedNote) {
    // Restored notes can be gone back to again.
    gone = new Set();
    invalidateMissingLinks();
    await sidebar?.refresh();
    show(note, false);
  }

  // Bumped to remount the editor on the same note, e.g. after a bulk move.
  let editorRevision = $state(0);

  /** Flushes the open note's pending autosave if it is in `ids`; returns its id. */
  async function flushIfIn(ids: number[]): Promise<number | null> {
    const id = opened?.note.id ?? null;
    if (id === null || !ids.includes(id)) return null;
    await editor?.flush();
    return id;
  }

  async function moveNotes(ids: number[], folder: string, sources: string[]): Promise<boolean> {
    const open = await flushIfIn(ids);
    try {
      await api.moveNotes(ids, folder);
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    error = "";
    // Links may have been rewritten, or their notes trashed.
    linksRevision++;
    invalidateMissingLinks();
    await sidebar?.refresh([...sources, folder]);
    // Reopen, so its folder field and any rewritten links are current.
    if (open !== null) {
      try {
        show(await api.reloadNote(open), false);
        editorRevision++;
      } catch (e) {
        error = errorMessage(e);
      }
    }
    return true;
  }

  async function moveFolder(from: string, to: string): Promise<boolean> {
    // The open note is flushed and reopened if it is in the folder or below it.
    const inside = summary && rebase(summary.folder, from, from) !== null ? summary.id : null;
    const open = inside === null ? null : await flushIfIn([inside]);
    let moved: string;
    try {
      moved = await api.moveFolder(from, to);
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    error = "";
    // Links may have been rewritten, or their notes trashed.
    linksRevision++;
    invalidateMissingLinks();
    await sidebar?.folderMoved(from, moved);
    if (open !== null) {
      try {
        show(await api.reloadNote(open), false);
        editorRevision++;
      } catch (e) {
        error = errorMessage(e);
      }
    }
    return true;
  }

  async function editNotes(ids: number[], edit: MetadataEdit, sources: string[]): Promise<MetadataEditReport | null> {
    // Flush first, and reload after: the editor's next autosave would write the old
    // frontmatter back otherwise.
    const open = await flushIfIn(ids);
    let report: MetadataEditReport;
    try {
      report = await api.editNotesMetadata(ids, edit);
    } catch (e) {
      error = errorMessage(e);
      return null;
    }
    error = "";
    // Links may have been rewritten, or their notes trashed.
    linksRevision++;
    if (report.changed.length === 0) return report;
    await sidebar?.refresh(sources);
    if (open !== null && report.changed.includes(open)) {
      try {
        show(await api.reloadNote(open), false);
        editorRevision++;
      } catch (e) {
        error = errorMessage(e);
      }
    }
    return report;
  }

  /** Adds a suggested tag to the open note. Like a bulk edit: flush first, reload after. */
  async function acceptSuggestion(tag: string) {
    const id = opened?.note.id;
    if (id === undefined) return;
    await editor?.flush();
    // Reloading would drop edits that couldn't be saved; the editor shows why.
    if (editor?.unsaved()) return;
    try {
      const fresh = await api.acceptTagSuggestion(id, tag);
      sidebar?.noteSaved(fresh.note);
      show(fresh, false);
      editorRevision++;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  // Bumped to reload the open note's suggestions after a reject elsewhere.
  let suggestionRevision = $state(0);

  /** Accepts a tag on notes from the Suggestions view. Like a bulk edit: flush first, reload after. */
  async function acceptTag(ids: number[], tag: string, sources: string[]): Promise<MetadataEditReport | null> {
    const open = await flushIfIn(ids);
    // Reloading would drop edits that couldn't be saved; the editor shows why.
    if (open !== null && editor?.unsaved()) return null;
    let report: MetadataEditReport;
    try {
      report = await api.acceptTagSuggestions(tag, ids);
    } catch (e) {
      error = errorMessage(e);
      return null;
    }
    error = "";
    // Links may have been rewritten, or their notes trashed.
    linksRevision++;
    if (report.changed.length === 0) return report;
    await sidebar?.refresh(sources);
    if (open !== null && report.changed.includes(open)) {
      try {
        show(await api.reloadNote(open), false);
        editorRevision++;
      } catch (e) {
        error = errorMessage(e);
      }
    }
    return report;
  }

  async function rejectTag(ids: number[], tag: string): Promise<boolean> {
    try {
      await api.rejectTagSuggestions(tag, ids);
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    error = "";
    if (opened && ids.includes(opened.note.id)) suggestionRevision++;
    return true;
  }

  /** Settings → Tags → Review suggestions: back to the note, with the Suggestions view for `tag`. */
  async function reviewTag(tag: string) {
    await showNote();
    showLeft = true;
    await tick();
    sidebar?.reviewTag(tag);
  }

  async function deleteNotes(ids: number[], sources: string[]): Promise<boolean> {
    const title = ids.length === 1 ? (summary?.id === ids[0] ? summary.title : findNote(ids[0])?.title) : undefined;
    try {
      if (!(await confirmTrash(ids.length, title))) return false;
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    const open = await flushIfIn(ids);
    try {
      await api.trashNotes(ids);
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    error = "";
    // Links may have been rewritten, or their notes trashed.
    linksRevision++;
    invalidateMissingLinks();
    if (open !== null) opened = summary = meta = null;
    gone = new Set([...gone, ...ids]);
    void loadTrashCount();
    await sidebar?.refresh(sources);
    return true;
  }

  /** Moves a folder with everything in it to the trash, after asking with its counts. */
  async function deleteFolder(folder: string): Promise<boolean> {
    try {
      const contents = await api.folderContents(folder);
      if (contents.notes > 0 && !(await confirmFolderTrash(folder, contents))) return false;
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    // The open note is closed if it is in the folder or below it, as when it is trashed.
    const inside = summary && rebase(summary.folder, folder, folder) !== null ? summary.id : null;
    const open = inside === null ? null : await flushIfIn([inside]);
    try {
      await api.trashFolder(folder);
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
    error = "";
    // Links may have been rewritten, or their notes trashed.
    linksRevision++;
    invalidateMissingLinks();
    if (open !== null) opened = summary = meta = null;
    void loadTrashCount();
    return true;
  }

  async function restoredFolder() {
    gone = new Set();
    invalidateMissingLinks();
    await sidebar?.refresh();
  }

  async function deleted(id: number) {
    const changed = summary?.id === id ? [summary.folder] : [];
    if (opened?.note.id === id) opened = summary = meta = null;
    gone = new Set(gone).add(id);
    invalidateMissingLinks();
    void loadTrashCount();
    await sidebar?.refresh(changed);
  }
</script>

<svelte:window
  bind:innerWidth={windowWidth}
  bind:innerHeight={windowHeight}
  onkeydowncapture={onkeydown}
  onkeydown={onescape}
  onmousedowncapture={suppressSideButton}
  onauxclickcapture={suppressSideButton}
  onmouseupcapture={onmouseup}
  onpointerdown={activity}
  onpointermove={activity}
  onwheel={activity}
/>

<!-- Hidden, not unmounted, while locking or closing (#306): the editor still has the text to save. -->
<div
  class="workspace"
  class:closing={closing.hidden}
  inert={closing.hidden}
  aria-hidden={closing.hidden}
  class:no-left={!showLeft}
  class:no-right={!showRight}
  class:no-details={!details}
  class:with-activity={showActivity}
  class:reading={reading.on}
  style:--left="{leftColumn}px"
  style:--right="{rightColumn}px"
  style:--activity="{activityRow}px"
>
  <header data-hush="top-bar">
    <button
      class="ghost icon"
      onclick={() => (showLeft = !showLeft)}
      aria-pressed={showLeft}
      aria-label={showLeft ? "Hide note list" : "Show note list"}
      title={showLeft ? "Hide note list" : "Show note list"}
    >
      <Icon name="panelLeft" />
    </button>
    <div class="nav">
      <button
        class="ghost icon"
        onclick={() => navigate(-1)}
        disabled={!canBack}
        aria-label="Back"
        title={isMac ? "Back (Cmd [)" : "Back (Alt ←)"}
      >
        <Icon name="arrowLeft" />
      </button>
      <button
        class="ghost icon"
        onclick={() => navigate(1)}
        disabled={!canForward}
        aria-label="Forward"
        title={isMac ? "Forward (Cmd ])" : "Forward (Alt →)"}
      >
        <Icon name="arrowRight" />
      </button>
    </div>
    <div class="vault" title={vault.path}>
      <VaultIcon icon={vaultIcon} size={28} />
      <span class="names">
        <strong>{vault.name}</strong>
        <span class="path">{vault.path}</span>
      </span>
    </div>
    <div class="spacer"></div>
    <div class="group">
      <button class="primary" onclick={() => create(sidebar?.currentFolder() ?? "")}>
        <Icon name="plus" strokeWidth={2} />
        New note
        <span class="kbd">Ctrl N</span>
      </button>
      <button class="toggle" onclick={() => toggleView("graph")} aria-pressed={view === "graph"}>
        <Icon name="graph" />
        Graph
      </button>
      <button class="toggle" onclick={() => toggleView("import")} aria-pressed={view === "import"}>
        <Icon name="import" />
        Import
      </button>
      <button
        class="icon toggle"
        onclick={() => toggleView("settings")}
        aria-pressed={view === "settings"}
        aria-label="Settings"
        title="Settings"
      >
        <Icon name="sliders" />
      </button>
      <span class="divider" aria-hidden="true"></span>
      {#if locksIn !== null}
        <span class="countdown" title="Locks after {autoLockMinutes} idle minutes">
          <Icon name="clock" size={14} />
          Locks in {locksIn} min
        </span>
      {/if}
      <button onclick={lock}>
        <Icon name="lock" />
        Lock
        <span class="kbd">Ctrl L</span>
      </button>
    </div>
    <!-- Disabled, not removed, where there is no details panel, so the header doesn't shift. -->
    <button
      class="ghost icon"
      onclick={() => (showRight = !showRight)}
      disabled={!details}
      aria-pressed={showRight}
      aria-label={showRight ? "Hide details panel" : "Show details panel"}
      title={showRight ? "Hide details panel" : "Show details panel"}
    >
      <Icon name="panelRight" />
    </button>
  </header>

  {#if showLeft}
    <div class="left">
      <Sidebar
        bind:this={sidebar}
        selected={opened ? summary : null}
        {trashCount}
        trashOpen={view === "trash"}
        ontrash={() => toggleView("trash")}
        onselect={select}
        onmove={moveNotes}
        onmovefolder={moveFolder}
        ondelete={deleteNotes}
        ondeletefolder={deleteFolder}
        onedit={editNotes}
        onaccepttag={acceptTag}
        onrejecttag={rejectTag}
        activityOpen={showActivity}
        onactivity={() => (showActivity = !showActivity)}
      />
    </div>
    <ResizeHandle
      edge="right"
      label="Resize sidebar"
      size={leftColumn}
      min={LEFT.min}
      max={maxWidth(LEFT, rightColumn)}
      onresize={(w) => (leftWidth = w)}
      oncommit={(w) => saveWidth(LEFT, w)}
      onreset={() => resetWidth(LEFT)}
    />
  {/if}

  <main>
    {#if error}<p class="callout danger banner" role="alert"><Icon name="alert" />{error}</p>{/if}
    {#if importOpened}
      <div class="page" hidden={view !== "import"}><Import
          onimported={() => {
            invalidateMissingLinks();
            return sidebar?.refresh("all");
          }}
        /></div>
    {/if}
    {#if view === "settings"}
      <div class="page"><Settings onreviewtag={reviewTag} oncompacting={compactingChanged} onvaulticon={(icon) => (vaultIcon = icon)} /></div>
    {:else if view === "graph"}
      <GraphView
        centre={summary ? { id: summary.id, folder: summary.folder } : null}
        onopen={openFromGraph}
        onedit={select}
      />
    {:else if view === "trash"}
      <Trash
        onrestored={restored}
        onrestoredfolder={restoredFolder}
        oncount={(n) => (trashCount = n)}
        oncompact={() => void openStorageSettings()}
      />
    {:else if view === "note"}
      {#if reloading}
        <!-- Shown only when the vault is slow to answer: the text fades in after a moment. -->
        <div class="empty"><p class="muted late" role="status">Opening the note…</p></div>
      {:else if firstLoad && !opened}
        <!-- Right after unlock, until the last opened note has been read (#307). -->
        <div class="empty"><p class="muted" role="status">Opening the last note…</p></div>
      {:else if opened}
        {#key `${opened.note.id}:${editorRevision}`}
          <NoteEditor
            bind:this={editor}
            {opened}
            {focusTitle}
            bind:mode={editorMode}
            onsaved={saved}
            onrenamed={renamed}
            ondeleted={deleted}
            onwikilink={followLink}
            reading={reading.on}
            ontogglereading={toggleReading}
          />
        {/key}
      {:else}
        <div class="empty">
          <p class="muted">Select a note, or create one.</p>
          <button class="primary" onclick={() => create(sidebar?.currentFolder() ?? "")}>
            <Icon name="plus" strokeWidth={2} />
            New note
          </button>
        </div>
      {/if}
    {/if}
  </main>

  {#if details}
    {#if showRight}
      <div class="right" data-hush="details">
        {#if opened && summary && meta}
          <MetadataPanel
            {meta}
            {summary}
            onset={(key, values) => editor?.setField(key, values)}
            onaccept={acceptSuggestion}
            revision={suggestionRevision}
          />
          <LinkPanels
            id={summary.id}
            revision={linksRevision}
            {isOpen}
            ontoggle={toggleSection}
            onopen={view === "graph" ? openFromGraph : select}
            onfollow={followLink}
          />
          <RelatedNotes
            id={summary.id}
            revision={linksRevision}
            open={isOpen("related")}
            ontoggle={(open) => toggleSection("related", open)}
            onopen={view === "graph" ? openFromGraph : select}
          />
          <NoteInternals id={summary.id} updatedAt={summary.updatedAt} bind:open={showInternals} />
        {/if}
      </div>
      <ResizeHandle
        edge="left"
        label="Resize details panel"
        size={rightColumn}
        min={RIGHT.min}
        max={maxWidth(RIGHT, leftColumn)}
        onresize={(w) => (rightWidth = w)}
        oncommit={(w) => saveWidth(RIGHT, w)}
        onreset={() => resetWidth(RIGHT)}
      />
    {/if}
  {/if}

  {#if showActivity}
    <div class="activity-panel">
      <Activity onclose={() => (showActivity = false)} />
    </div>
    <ResizeHandle
      edge="top"
      label="Resize activity panel"
      size={activityRow}
      min={ACTIVITY.min}
      max={activityMax}
      onresize={(h) => (activityHeight = h)}
      oncommit={(h) => saveWidth(ACTIVITY, h)}
      onreset={() => {
        activityHeight = ACTIVITY.default;
        saveWidth(ACTIVITY, ACTIVITY.default);
      }}
    />
  {/if}
</div>

{#if linkMenu && !closing.hidden}
  <ContextMenu {...linkMenu} onclose={() => (linkMenu = null)} />
{/if}


<style>
  .workspace.closing {
    visibility: hidden;
  }

  /* --left, --right and --activity are set from the script (stored sizes, hidden columns). */
  .workspace {
    display: grid;
    grid-template-columns: var(--left) minmax(0, 1fr) var(--right);
    grid-template-rows: auto minmax(0, 1fr);
    grid-template-areas:
      "header header header"
      "left main right";
    height: 100vh;
  }

  .workspace.with-activity {
    grid-template-rows: auto minmax(0, 1fr) var(--activity);
    grid-template-areas:
      "header header header"
      "left main right"
      "activity activity activity";
  }

  .activity-panel {
    grid-area: activity;
    min-height: 0;
  }

  /* Reading mode (#266): only the note. The panels are hidden, not unmounted, so the
     sidebar keeps its scroll, open folders and search. */
  .workspace.reading {
    grid-template-columns: 0 minmax(0, 1fr) 0;
    grid-template-rows: 0 minmax(0, 1fr) 0;
    grid-template-areas:
      "header header header"
      "left main right"
      "activity activity activity";
  }

  .workspace.reading > :global(:not(main)) {
    display: none;
  }

  header {
    grid-area: header;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }

  .nav {
    display: flex;
    gap: 2px;
  }

  .vault {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .names {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.25;
  }

  .names strong {
    font-weight: 600;
  }

  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--mono);
    font-size: var(--fs-sm);
    color: var(--muted);
  }

  .spacer {
    flex: 1 1 0;
  }

  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .group .icon {
    color: var(--text-2);
  }

  .toggle[aria-pressed="true"] {
    border-color: var(--accent);
    color: var(--accent);
  }

  .group .icon.toggle[aria-pressed="true"] {
    color: var(--accent);
  }

  .divider {
    width: 1px;
    height: 20px;
    background: var(--border);
  }

  .countdown {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--muted);
  }

  .workspace > :global(.handle.right) {
    grid-area: left;
  }

  .workspace > :global(.handle.left) {
    grid-area: right;
  }

  .workspace > :global(.handle.top) {
    grid-area: activity;
  }

  .left {
    grid-area: left;
    min-height: 0;
    border-right: 1px solid var(--border);
    background: var(--panel);
  }

  main {
    grid-area: main;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
  }

  main > :global(*:last-child) {
    flex: 1;
    min-height: 0;
  }

  .right {
    grid-area: right;
    min-height: 0;
    overflow-y: auto;
    border-left: 1px solid var(--border);
    background: var(--panel);
  }

  .banner {
    border-radius: 0;
  }

  .page {
    /* Read by sticky footers (RulesEditor) to dock flush with the bottom edge. */
    --page-pad-bottom: 48px;
    overflow-y: auto;
    padding: 32px 16px var(--page-pad-bottom);
  }

  .page[hidden] {
    display: none;
  }

  .empty {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 12px;
  }

  .empty p {
    margin: 0;
  }

  /* Hidden for the first moments, so a note that arrives at once doesn't flash a message. */
  .empty .late {
    animation: late 0.2s 0.3s both;
  }

  @keyframes late {
    from {
      opacity: 0;
    }
  }
</style>
