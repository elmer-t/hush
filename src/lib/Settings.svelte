<script lang="ts">
  import { onMount, tick } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { listen } from "@tauri-apps/api/event";
  import {
    api,
    errorMessage,
    GPU_STATUS_EVENT,
    VAULT_CHECK_EVENT,
    VAULT_REBUILD_EVENT,
    type CheckProgress,
    type Compacted,
    type GpuStatus,
    type MemorySecurity,
    type Rebuilt,
    type ThemeState,
    type VaultCheck,
    type VaultIcon,
    type VaultSpace,
    type VaultUpgrade,
  } from "$lib/api";
  import { chooseNoTheme, tryTheme, userTheme } from "$lib/userTheme.svelte";
  import { compactNote, elapsedText } from "$lib/compact";
  import { checkParts, checkStepText, checkSummary, partStateText, rebuildStepText } from "$lib/vaultCheck";
  import { formatSize } from "$lib/size";
  import { gpuText } from "$lib/gpu";
  import { licenceSummary } from "$lib/notices";
  import ModelSettings from "$lib/ModelSettings.svelte";
  import Icon from "$lib/Icon.svelte";
  import { notePositions } from "$lib/notePositions";
  import PassphraseStrength from "$lib/PassphraseStrength.svelte";
  import { weakPassphraseQuestion } from "$lib/passphrase";
  import { spelling } from "$lib/spelling.svelte";
  import TagSettings from "$lib/TagSettings.svelte";
  import VaultIconPicker from "$lib/VaultIconPicker.svelte";
  import { setThemePreference, themePreference, type ThemePreference } from "$lib/theme";

  type Props = {
    /** Opens the Suggestions view for a tag. */
    onreviewtag: (tag: string) => void;
    /** Called when compacting starts (true) and ends (false). */
    oncompacting?: (running: boolean) => void;
    /** Called when the vault's icon was changed, so the top bar follows at once. */
    onvaulticon?: (icon: VaultIcon | null) => void;
  };
  let { onreviewtag, oncompacting, onvaulticon }: Props = $props();

  // Held here and in the top bar only, never in localStorage: it is vault data (#241).
  let vaultIcon = $state<VaultIcon | null>(null);
  let vaultIconError = $state("");
  /** What the vault holds, as far as the answers so far tell. */
  let storedVaultIcon: VaultIcon | null = null;
  /** The last choice; the read on mount gives way to it. */
  let vaultIconChosen = false;
  /** Writes go to the vault one at a time, in the order chosen. */
  let vaultIconWrites: Promise<void> = Promise.resolve();
  let vaultIconPending = 0;

  /** Shows the choice at once and stores it in the vault; a failed write puts back what the vault holds. */
  function chooseVaultIcon(icon: VaultIcon | null) {
    vaultIconChosen = true;
    vaultIconError = "";
    vaultIcon = icon;
    onvaulticon?.(icon);
    vaultIconPending++;
    vaultIconWrites = vaultIconWrites.then(async () => {
      try {
        await api.setVaultIcon(icon);
        storedVaultIcon = icon;
      } catch (e) {
        vaultIconError = errorMessage(e);
      }
      // After the last write, show what was stored: the choice, unless its write failed.
      if (--vaultIconPending === 0 && vaultIcon !== storedVaultIcon) {
        vaultIcon = storedVaultIcon;
        onvaulticon?.(storedVaultIcon);
      }
    });
  }

  let theme = $state<ThemePreference>(themePreference());
  const THEMES: { value: ThemePreference; label: string }[] = [
    { value: "system", label: "System" },
    { value: "light", label: "Light" },
    { value: "dark", label: "Dark" },
  ];

  function chooseTheme(value: ThemePreference) {
    theme = value;
    setThemePreference(value);
  }

  // Custom themes (#256). `null` until the app has answered: the controls are then disabled.
  let themes = $state<ThemeState | null>(null);
  let themeBusy = $state(false);
  let themeStatus = $state("");
  let themeError = $state("");
  let wordError = $state("");
  // While a theme is on trial the question is answered first: no second theme under it.
  const themeLocked = $derived(themes === null || themeBusy || userTheme.trial !== null);

  /** Asks the app for the themes folder as it is now. */
  async function loadThemes() {
    themes = await api.themeState().catch(() => null);
  }

  /** Runs one action of the custom theme controls, then shows the folder as it is now. */
  async function themeAction(act: () => Promise<string | void>) {
    themeError = themeStatus = "";
    themeBusy = true;
    try {
      themeStatus = (await act()) ?? "";
    } catch (e) {
      themeError = errorMessage(e);
    }
    await loadThemes();
    themeBusy = false;
  }

  const chooseCustomTheme = (name: string) => themeAction(() => (name === "" ? chooseNoTheme() : tryTheme(name)));
  // Reads the folder again, and the theme in use: an edited file goes on trial like a new one.
  const reloadThemes = () => themeAction(async () => (userTheme.applied ? tryTheme(userTheme.applied) : undefined));
  const createStarterTheme = () => themeAction(async () => `Made ${await api.createStarterTheme()} in the themes folder. Choose it above to try it.`);
  const openThemesFolder = () => themeAction(() => api.openThemesFolder());

  let minutes = $state(10);
  let minutesStatus = $state("");
  let minutesError = $state("");

  let current = $state("");
  let next = $state("");
  let confirm = $state("");
  let changing = $state(false);
  let passphraseStatus = $state("");
  let passphraseError = $state("");
  // The very weak new passphrase the form has asked about once: submitting it again uses it.
  let weakAsked = $state("");
  // Shown until that passphrase is submitted again or edited.
  const weakQuestion = $derived(weakAsked && weakAsked === next ? weakPassphraseQuestion(next) : null);

  let memory = $state<MemorySecurity | null>(null);
  let wipeMemory = $state(false);
  let memoryError = $state("");

  let confirmTrash = $state(true);
  let allCores = $state(false);
  let coresError = $state("");
  let gpu = $state<GpuStatus | null>(null);
  let useGpu = $state(true);
  let gpuError = $state("");
  let confirmError = $state("");

  let trashDays = $state(30);
  let trashStatus = $state("");
  let trashError = $state("");

  let recentCount = $state(10);
  let recentStatus = $state("");
  let recentError = $state("");
  let restorePosition = $state(true);
  let restoreError = $state("");

  let space = $state<VaultSpace | null>(null);
  let compacting = $state(false);
  let compactStarted = $state(0);
  let compactNow = $state(0);
  let compacted = $state<Compacted | null>(null);
  let compactError = $state("");
  let compactDialog = $state<HTMLDialogElement>();

  // Check and repair (#333). One task at a time holds the vault, like compacting.
  let task = $state<"check" | "rebuild" | null>(null);
  let taskStarted = $state(0);
  let taskNow = $state(0);
  let taskStopping = $state(false);
  let taskDialog = $state<HTMLDialogElement>();
  let checkProgress = $state<CheckProgress | null>(null);
  let rebuildProgress = $state<VaultUpgrade | null>(null);
  let checked = $state<VaultCheck | null>(null);
  let rebuilt = $state<Rebuilt | null>(null);
  let rebuildStopped = $state(false);
  let repairError = $state("");

  let author = $state("");
  let authorStatus = $state("");
  let authorError = $state("");

  let version = $state("");
  /** THIRD_PARTY_NOTICES.md, read when first shown (it is large). */
  let notices = $state<string | null>(null);
  let showNotices = $state(false);
  let noticesError = $state("");
  const families = $derived(notices ? licenceSummary(notices) : []);

  const SECTIONS = [
    { id: "settings-general", label: "General" },
    { id: "settings-security", label: "Security" },
    { id: "settings-tags", label: "Tags" },
    { id: "model-settings", label: "Model" },
    { id: "settings-indexing", label: "Indexing" },
    { id: "settings-trash", label: "Trash" },
    { id: "settings-storage", label: "Storage" },
    { id: "settings-about", label: "About" },
  ];
  let root = $state<HTMLElement>();
  let active = $state(SECTIONS[0].id);
  /** Set while a menu click scrolls the page, so the sections it passes don't light up. */
  let jumping: string | null = null;

  /** The element that scrolls the settings: the workspace page, or the document. */
  function scroller(el: HTMLElement): HTMLElement {
    for (let p = el.parentElement; p; p = p.parentElement) {
      const y = getComputedStyle(p).overflowY;
      if (y === "auto" || y === "scroll") return p;
    }
    return document.documentElement;
  }

  /** The last section whose header has scrolled past the top; the last one at the bottom. */
  function track(box: HTMLElement) {
    if (jumping) return;
    const top = box === document.documentElement ? 0 : box.getBoundingClientRect().top;
    // Below the stacked menu on a narrow page, near the top otherwise.
    const line = top + (root?.querySelector(".menu")?.getBoundingClientRect().height ?? 0) + 24;
    let found = SECTIONS[0].id;
    for (const s of SECTIONS) {
      const el = document.getElementById(s.id);
      if (el && el.getBoundingClientRect().top <= Math.max(line, top + 96)) found = s.id;
    }
    if (box.scrollTop > 0 && box.scrollTop + box.clientHeight >= box.scrollHeight - 2) {
      found = SECTIONS[SECTIONS.length - 1].id;
    }
    active = found;
  }

  function jump(e: MouseEvent, id: string) {
    // The hash would go to the SvelteKit router.
    e.preventDefault();
    const el = document.getElementById(id);
    if (!el) return;
    active = jumping = id;
    const menu = root?.querySelector(".menu");
    if (menu && root && menu.getBoundingClientRect().width >= root.getBoundingClientRect().width - 1) {
      // Narrow page: the menu is a bar across the top, so stop below it.
      const box = scroller(root);
      const boxTop = box === document.documentElement ? 0 : box.getBoundingClientRect().top;
      const below = menu.getBoundingClientRect().bottom - boxTop;
      box.scrollTo({ top: box.scrollTop + el.getBoundingClientRect().top - boxTop - below - 12, behavior: "smooth" });
    } else {
      el.scrollIntoView({ block: "start", behavior: "smooth" });
    }
    el.querySelector<HTMLElement>("h2")?.focus({ preventScroll: true });
  }

  async function removeWord(word: string) {
    wordError = "";
    try {
      await spelling.remove(word);
    } catch (e) {
      wordError = errorMessage(e);
    }
  }

  onMount(() => {
    if (!root) return;
    const box = scroller(root);
    const target: HTMLElement | Window = box === document.documentElement ? window : box;
    let frame = 0;
    const onScroll = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => track(box));
    };
    // A user scroll (wheel, keys, scrollbar) after a jump ends it.
    const onScrollEnd = () => {
      jumping = null;
    };
    const release = () => {
      jumping = null;
    };
    target.addEventListener("scroll", onScroll, { passive: true });
    target.addEventListener("scrollend", onScrollEnd);
    box.addEventListener("wheel", release, { passive: true });
    box.addEventListener("keydown", release);
    track(box);
    return () => {
      cancelAnimationFrame(frame);
      target.removeEventListener("scroll", onScroll);
      target.removeEventListener("scrollend", onScrollEnd);
      box.removeEventListener("wheel", release);
      box.removeEventListener("keydown", release);
    };
  });

  onMount(() => {
    const unlisten = listen<GpuStatus>(GPU_STATUS_EVENT, (e) => (gpu = e.payload));
    return () => void unlisten.then((stop) => stop());
  });

  onMount(async () => {
    getVersion().then((v) => (version = v), () => {});
    void loadSpace();
    api.indexAllCores().then((on) => (allCores = on), () => {});
    void loadThemes();
    void spelling.load();
    api.memorySecurity().then((m) => ((memory = m), (wipeMemory = m.on)), () => {});
    api.gpuStatus().then((s) => ((gpu = s), (useGpu = s.enabled)), () => {});
    api.restorePosition().then((on) => (restorePosition = on), () => {});
    api.vaultIcon().then((icon) => {
      if (vaultIconChosen) return;
      vaultIcon = storedVaultIcon = icon;
    }, () => {});
    [minutes, author, trashDays, confirmTrash, recentCount] = await Promise.all([
      api.autoLockMinutes(),
      api.defaultAuthor().then((a) => a ?? ""),
      api.trashDays(),
      api.confirmTrash(),
      api.recentOpenedCount(),
    ]);
  });

  async function toggleNotices() {
    noticesError = "";
    if (!showNotices && notices === null) {
      try {
        notices = await api.thirdPartyNotices();
      } catch (err) {
        noticesError = errorMessage(err);
        return;
      }
    }
    showNotices = !showNotices;
  }

  async function saveWipeMemory() {
    memoryError = "";
    try {
      memory = await api.setMemorySecurity(wipeMemory);
    } catch (err) {
      memoryError = errorMessage(err);
      wipeMemory = !wipeMemory;
    }
  }

  async function saveAllCores() {
    coresError = "";
    try {
      await api.setIndexAllCores(allCores);
    } catch (err) {
      coresError = errorMessage(err);
      allCores = !allCores;
    }
  }

  async function saveUseGpu() {
    gpuError = "";
    try {
      await api.setIndexGpu(useGpu);
      gpu = await api.gpuStatus();
    } catch (err) {
      gpuError = errorMessage(err);
      useGpu = !useGpu;
    }
  }

  // Saved on change: a checkbox has no Save button.
  async function saveConfirmTrash() {
    confirmError = "";
    try {
      await api.setConfirmTrash(confirmTrash);
    } catch (err) {
      confirmError = errorMessage(err);
      confirmTrash = !confirmTrash;
    }
  }

  // Saved on change, like the other checkboxes. Off deletes the positions in the vault
  // and in this session's memory.
  async function saveRestorePosition() {
    restoreError = "";
    try {
      await api.setRestorePosition(restorePosition);
      notePositions.setEnabled(restorePosition);
    } catch (err) {
      restoreError = errorMessage(err);
      restorePosition = !restorePosition;
    }
  }

  /**
   * Runs a check or a rebuild behind a modal dialog, as `compact` does: the backend
   * holds the vault until it is done or stopped.
   */
  async function runTask(kind: "check" | "rebuild") {
    repairError = "";
    rebuildStopped = false;
    if (kind === "check") checked = null;
    else rebuilt = null;
    checkProgress = rebuildProgress = null;
    taskStopping = false;
    task = kind;
    taskStarted = taskNow = Date.now();
    const ticker = setInterval(() => (taskNow = Date.now()), 1000);
    const unlisten =
      kind === "check"
        ? listen<CheckProgress>(VAULT_CHECK_EVENT, (e) => (checkProgress = e.payload))
        : listen<VaultUpgrade>(VAULT_REBUILD_EVENT, (e) => (rebuildProgress = e.payload));
    oncompacting?.(true);
    await tick();
    taskDialog?.showModal();
    try {
      if (kind === "check") {
        checked = await api.checkVault();
      } else {
        rebuilt = await api.rebuildSearchIndex();
        rebuildStopped = rebuilt === null;
        // The last check describes the index as it was.
        if (rebuilt) checked = null;
      }
    } catch (err) {
      repairError = errorMessage(err);
    } finally {
      clearInterval(ticker);
      void unlisten.then((stop) => stop());
      taskDialog?.close();
      task = null;
      oncompacting?.(false);
      await loadSpace();
    }
  }

  async function stopTask() {
    taskStopping = true;
    try {
      await api.stopVaultTask();
    } catch (err) {
      repairError = errorMessage(err);
    }
  }

  async function saveTrashDays(e: SubmitEvent) {
    e.preventDefault();
    trashStatus = trashError = "";
    try {
      await api.setTrashDays(trashDays);
      trashStatus = "Saved.";
    } catch (err) {
      trashError = errorMessage(err);
    }
  }

  async function loadSpace() {
    try {
      space = await api.vaultSpace();
    } catch (err) {
      compactError = errorMessage(err);
    }
  }

  /**
   * Compacts the vault. The backend holds the vault until it is done, so a modal
   * dialog covers the app meanwhile: nothing else could reach the vault anyway.
   */
  async function compact() {
    compacted = null;
    compactError = "";
    compacting = true;
    compactStarted = compactNow = Date.now();
    const ticker = setInterval(() => (compactNow = Date.now()), 1000);
    oncompacting?.(true);
    await tick();
    compactDialog?.showModal();
    try {
      compacted = await api.compactVault();
    } catch (err) {
      compactError = errorMessage(err);
    } finally {
      clearInterval(ticker);
      compactDialog?.close();
      compacting = false;
      oncompacting?.(false);
      await loadSpace();
    }
  }

  async function saveRecentCount(e: SubmitEvent) {
    e.preventDefault();
    recentStatus = recentError = "";
    try {
      await api.setRecentOpenedCount(recentCount);
      recentStatus = "Saved.";
    } catch (err) {
      recentError = errorMessage(err);
    }
  }

  async function clearRecent() {
    recentStatus = recentError = "";
    try {
      await api.clearRecentOpened();
      // The vault dropped the positions with the list; the session's go too.
      notePositions.clear();
      recentStatus = "List cleared.";
    } catch (err) {
      recentError = errorMessage(err);
    }
  }

  async function saveAuthor(e: SubmitEvent) {
    e.preventDefault();
    authorStatus = authorError = "";
    try {
      await api.setDefaultAuthor(author);
      authorStatus = "Saved.";
    } catch (err) {
      authorError = errorMessage(err);
    }
  }

  async function saveMinutes(e: SubmitEvent) {
    e.preventDefault();
    minutesStatus = minutesError = "";
    try {
      await api.setAutoLockMinutes(minutes);
      minutesStatus = "Saved.";
    } catch (err) {
      minutesError = errorMessage(err);
    }
  }

  async function changePassphrase(e: SubmitEvent) {
    e.preventDefault();
    passphraseStatus = passphraseError = "";
    if (next !== confirm) {
      passphraseError = "The new passphrases do not match.";
      return;
    }
    if (weakAsked !== next && weakPassphraseQuestion(next)) {
      weakAsked = next;
      return;
    }
    changing = true;
    try {
      await api.changePassphrase(current, next);
      passphraseStatus = "Passphrase changed.";
      current = next = confirm = weakAsked = "";
    } catch (err) {
      passphraseError = errorMessage(err);
    } finally {
      changing = false;
    }
  }
</script>

<div class="frame" bind:this={root}>
<div class="settings" data-hush="settings">
  <nav class="menu" aria-label="Settings sections">
    <h1>Settings</h1>
    <ul>
      {#each SECTIONS as s, i (s.id)}
        <li>
          <a href="#{s.id}" aria-current={active === s.id ? "true" : undefined} onclick={(e) => jump(e, s.id)}>
            <span class="num" aria-hidden="true">{String(i + 1).padStart(2, "0")}</span>
            {s.label}
          </a>
        </li>
      {/each}
    </ul>
  </nav>

  <div class="sections">
    <section data-hush="settings-section" id="settings-general" aria-labelledby="settings-general-h">
      <h2 id="settings-general-h" tabindex="-1"><span class="num" aria-hidden="true">01</span>General</h2>
      <div class="card">
        <h3>Vault icon</h3>
        <VaultIconPicker value={vaultIcon} onchange={chooseVaultIcon} />
        <p class="muted">
          Shown next to the vault's name while it is unlocked. Kept inside the vault, so the unlock screen doesn't show
          it.
        </p>
        {#if vaultIconError}<p class="error" role="alert">{vaultIconError}</p>{/if}
      </div>

      <div class="card">
        <h3 id="theme-h">Theme</h3>
        <div data-hush="tabs" class="segmented" role="group" aria-labelledby="theme-h">
          {#each THEMES as t (t.value)}
            <button type="button" aria-pressed={theme === t.value} onclick={() => chooseTheme(t.value)}>{t.label}</button>
          {/each}
        </div>
        <p class="muted">System follows the operating system's setting. Stored on this device, not in the vault.</p>

        <div class="custom-theme" data-custom-themes={themes ? "ready" : undefined}>
          <label>
            Custom theme
            <select
              value={userTheme.applied ?? ""}
              disabled={themeLocked}
              onchange={(e) => chooseCustomTheme(e.currentTarget.value)}
            >
              <option value="">None</option>
              {#each themes?.themes ?? [] as name (name)}
                <option value={name}>{name}</option>
              {/each}
            </select>
          </label>
          <div class="actions start">
            <button type="button" disabled={themeLocked} onclick={openThemesFolder}>Open themes folder</button>
            <button type="button" disabled={themeLocked} onclick={reloadThemes}>Reload</button>
            <button type="button" disabled={themeLocked} onclick={createStarterTheme}>Create starter theme</button>
          </div>
          {#if themes}
            <p class="muted">
              A theme is a <code>.css</code> file in <code>{themes.folder}</code>. It can restyle everything in Hush,
              and can hide or imitate parts of it, so use only themes you wrote or have read. Fonts and images go in the
              same folder and are named by a relative <code>url()</code>; nothing is loaded from the internet. Hush asks
              before it keeps one. If a theme makes Hush unusable, start it with <code class="nowrap">--safe-mode</code>.
            </p>
            {#if themes.safeMode && themes.chosen && !userTheme.applied}
              <p class="muted" data-safe-mode-run>
                Hush was started with <code class="nowrap">--safe-mode</code>, so <strong>{themes.chosen}</strong> is not applied this
                time. It applies again at the next start. Choose None to stop using it.
              </p>
            {/if}
          {/if}
          {#if themeStatus}<p class="muted" role="status">{themeStatus}</p>{/if}
          {#if themeError}<p class="error" role="alert">{themeError}</p>{/if}
        </div>
      </div>

      <div class="card" data-spelling>
        <h3>Spelling</h3>
        <label class="check">
          <input type="checkbox" bind:checked={() => spelling.on, (on) => spelling.setOn(on)} />
          Check spelling
        </label>
        {#each spelling.languages as language (language.id)}
          <label class="check sub">
            <input
              type="checkbox"
              disabled={!spelling.on}
              bind:checked={() => spelling.uses(language.id), (on) => spelling.setLanguage(language.id, on)}
            />
            {language.name}
          </label>
        {/each}
        <p class="muted">
          Underlines misspelled words in the note. A word is right when one of the languages knows it. Checked on this
          computer; the choice is stored on this device, not in the vault.
        </p>
        {#if spelling.error}<p class="error" role="alert">{spelling.error}</p>{/if}

        <h4 id="own-words-h">Your own words</h4>
        {#if spelling.personal.length > 0}
          <ul class="words" aria-labelledby="own-words-h">
            {#each spelling.personal as word (word)}
              <li>
                {word}
                <button type="button" class="ghost" aria-label="Remove {word}" onclick={() => removeWord(word)}>
                  <Icon name="close" size={12} />
                </button>
              </li>
            {/each}
          </ul>
        {/if}
        <p class="muted">
          Never underlined. Add one by right-clicking an underlined word in a note. Kept inside the vault, per vault.
        </p>
        {#if wordError}<p class="error" role="alert">{wordError}</p>{/if}
      </div>

      <form class="card" onsubmit={saveAuthor}>
        <h3>Default author</h3>
        <label>
          Added to the frontmatter of new notes
          <input bind:value={author} placeholder="No default author" />
        </label>
        {#if authorError}<p class="error" role="alert">{authorError}</p>{/if}
        <div class="actions">
          {#if authorStatus}<span class="muted">{authorStatus}</span>{/if}
          <button type="submit">Save</button>
        </div>
      </form>

      <form class="card" onsubmit={saveRecentCount}>
        <h3>Recently opened notes</h3>
        <label>
          How many notes the "Recently opened" list keeps (0 = off)
          <input type="number" min="0" max="1000" step="1" bind:value={recentCount} required />
        </label>
        <p class="muted">Kept inside the vault, per vault. Turning it off clears the list.</p>
        <label class="check">
          <input type="checkbox" bind:checked={restorePosition} onchange={saveRestorePosition} />
          Reopen notes where you left off
        </label>
        <p class="muted">
          Remembers the cursor and the scroll position of the notes in this list, inside the vault. Turning it off
          deletes them. With the list off, they are kept only until the vault locks.
        </p>
        {#if restoreError}<p class="error" role="alert">{restoreError}</p>{/if}
        {#if recentError}<p class="error" role="alert">{recentError}</p>{/if}
        <div class="actions">
          {#if recentStatus}<span class="muted">{recentStatus}</span>{/if}
          <button type="button" onclick={clearRecent}>Clear list</button>
          <button type="submit">Save</button>
        </div>
      </form>
    </section>

    <section data-hush="settings-section" id="settings-security" aria-labelledby="settings-security-h">
      <h2 id="settings-security-h" tabindex="-1"><span class="num" aria-hidden="true">02</span>Security</h2>
      <form class="card" onsubmit={saveMinutes}>
        <h3>Auto-lock</h3>
        <label>
          Lock after this many idle minutes
          <input type="number" min="1" max="1440" step="1" bind:value={minutes} required />
        </label>
        {#if minutesError}<p class="error" role="alert">{minutesError}</p>{/if}
        <div class="actions">
          {#if minutesStatus}<span class="muted">{minutesStatus}</span>{/if}
          <button type="submit">Save</button>
        </div>
      </form>

      <form class="card" onsubmit={changePassphrase}>
        <h3>Change passphrase</h3>
        <label>
          Current passphrase
          <input type="password" autocomplete="off" bind:value={current} disabled={changing} required />
        </label>
        <div class="new-passphrase">
          <label>
            New passphrase
            <input
              type="password"
              autocomplete="off"
              aria-describedby="new-passphrase-strength"
              bind:value={next}
              oninput={() => (weakAsked = "")}
              disabled={changing}
              required
            />
          </label>
          <PassphraseStrength passphrase={next} id="new-passphrase-strength" question={weakQuestion} />
        </div>
        <label>
          Repeat new passphrase
          <input type="password" autocomplete="off" bind:value={confirm} disabled={changing} required />
        </label>
        <p class="muted">There is no recovery. Make sure you can remember the new passphrase.</p>
        {#if passphraseError}<p class="error" role="alert">{passphraseError}</p>{/if}
        <div class="actions">
          {#if passphraseStatus}<span class="muted">{passphraseStatus}</span>{/if}
          <button type="submit" class="primary" disabled={changing}>
            {changing ? "Changing…" : weakQuestion ? "Use it anyway" : "Change passphrase"}
          </button>
        </div>
      </form>

      <div class="card">
        <h3>Memory wiping</h3>
        <label class="check">
          <input type="checkbox" bind:checked={wipeMemory} onchange={saveWipeMemory} />
          Wipe decrypted vault data from memory when Hush is done with it
        </label>
        <p class="muted">
          Makes it harder to recover note text from this computer's memory after the vault locks. It slows Hush down:
          searching by words takes 3–4 times as long, and imports about twice as long. Worth it only if someone else
          could read this computer's memory. Applies to this computer, from the next time Hush starts.
        </p>
        {#if memory && memory.on !== memory.active}
          <p role="status">Restart Hush to turn memory wiping {memory.on ? "on" : "off"}.</p>
        {/if}
        {#if memoryError}<p class="error" role="alert">{memoryError}</p>{/if}
      </div>
    </section>

    <section data-hush="settings-section" id="settings-tags" aria-labelledby="settings-tags-h">
      <h2 id="settings-tags-h" tabindex="-1"><span class="num" aria-hidden="true">03</span>Tags</h2>
      <TagSettings onreview={onreviewtag} />
    </section>

    <!-- The id is what "why is this off" links scroll to (Workspace.openModelSettings). -->
    <section data-hush="settings-section" id="model-settings" aria-labelledby="model-settings-h">
      <h2 id="model-settings-h" tabindex="-1"><span class="num" aria-hidden="true">04</span>Model</h2>
      <ModelSettings />
    </section>

    <section data-hush="settings-section" id="settings-indexing" aria-labelledby="settings-indexing-h">
      <h2 id="settings-indexing-h" tabindex="-1"><span class="num" aria-hidden="true">05</span>Indexing</h2>
      <div class="card">
        <p class="muted">
          Hush works out what each note is about on this computer, in the background. Indexing pauses while the vault
          is locked and picks up where it left off, most recently changed notes first.
        </p>
        <label class="check">
          <input type="checkbox" bind:checked={allCores} onchange={saveAllCores} />
          Use all cores while indexing (faster, but the computer may get busy and warm)
        </label>
        {#if coresError}<p class="error" role="alert">{coresError}</p>{/if}
        <label class="check">
          <input type="checkbox" bind:checked={useGpu} onchange={saveUseGpu} />
          Use the GPU for models made for it (Windows, through DirectML)
        </label>
        {#if gpu}<p class="muted" role="status">{gpuText(gpu)}</p>{/if}
        {#if gpuError}<p class="error" role="alert">{gpuError}</p>{/if}
      </div>
    </section>

    <section data-hush="settings-section" id="settings-trash" aria-labelledby="settings-trash-h">
      <h2 id="settings-trash-h" tabindex="-1"><span class="num" aria-hidden="true">06</span>Trash</h2>
      <form class="card" onsubmit={saveTrashDays}>
        <label>
          Delete notes in the trash forever after this many days (0 = never)
          <input type="number" min="0" max="3650" step="1" bind:value={trashDays} required />
        </label>
        <p class="muted">Checked each time the vault is unlocked.</p>
        <label class="check">
          <input type="checkbox" bind:checked={confirmTrash} onchange={saveConfirmTrash} />
          Confirm before moving notes to the trash
        </label>
        {#if confirmError}<p class="error" role="alert">{confirmError}</p>{/if}
        {#if trashError}<p class="error" role="alert">{trashError}</p>{/if}
        <div class="actions">
          {#if trashStatus}<span class="muted">{trashStatus}</span>{/if}
          <button type="submit">Save</button>
        </div>
      </form>
    </section>

    <section data-hush="settings-section" id="settings-storage" aria-labelledby="settings-storage-h">
      <h2 id="settings-storage-h" tabindex="-1"><span class="num" aria-hidden="true">07</span>Storage</h2>
      <div class="card compact">
        <h3>Compact vault</h3>
        <p class="muted">
          Deleting notes frees space inside the vault file, and new notes reuse it, but the file doesn't get smaller.
          Compacting rewrites the file without the free space.
        </p>
        {#if space}
          <dl class="sizes">
            <div>
              <dt>Vault file</dt>
              <dd>{formatSize(space.fileBytes)}</dd>
            </div>
            <div>
              <dt>Free space inside</dt>
              <dd>{formatSize(space.reclaimableBytes)}</dd>
            </div>
            <div>
              <dt>In the trash</dt>
              <dd>
                {space.trashNotes.toLocaleString()}
                {space.trashNotes === 1 ? "note" : "notes"}{#if space.trashNotes > 0}, about {formatSize(
                    space.trashTextBytes,
                  )} of text{/if}
              </dd>
            </div>
          </dl>
          <p role="status">{compactNote(space)}</p>
          {#if space.trashNotes > 0}
            <p class="muted">
              Notes in the trash still take their space. Empty the trash first to give that back too.
            </p>
          {/if}
          {#if space.worthCompacting}
            <p class="muted">
              Needs about {formatSize(space.neededBytes)} of free disk space on the vault's drive. It can take several
              minutes on a large vault, and Hush can't be used meanwhile. If it is stopped, the vault stays as it was.
            </p>
          {/if}
        {/if}
        {#if compacted}
          <p role="status">
            Compacted: {formatSize(compacted.beforeBytes)} → {formatSize(compacted.afterBytes)} in {elapsedText(
              compacted.millis,
            )}.
          </p>
        {/if}
        {#if compactError}<p class="error" role="alert">{compactError}</p>{/if}
        <div class="actions">
          <button class="primary" onclick={compact} disabled={compacting || !space?.worthCompacting}>
            {compacting ? "Compacting…" : "Compact now"}
          </button>
        </div>
      </div>
      <div class="card repair">
        <h3>Check and repair</h3>
        <p class="muted">
          Checking reads the whole vault file and says whether it is damaged and where. It changes nothing in the
          vault.
        </p>
        <p class="muted">
          The search index is made from your notes. Rebuilding it empties the index and fills it from the notes again;
          no note is changed. It needs free disk space of about the size of all your note text. If it is stopped or
          fails, the index stays as it was.
        </p>
        <p class="muted">
          Both can take a long time on a large vault, and Hush can't be used meanwhile. Make a copy of the vault file
          with Hush closed before you repair a damaged vault.
        </p>
        {#if checked}
          <p role="status" class:error={checked.verdict !== "healthy"}>{checkSummary(checked)}</p>
          <dl class="parts">
            {#each checkParts(checked) as part (part.step)}
              <div>
                <dt>{part.label}</dt>
                <dd class:error={part.state === "problems"} class:muted={part.state === "skipped"}>
                  {partStateText(part)}
                </dd>
                {#if part.problems.length}
                  <dd class="problems">
                    <ul>
                      {#each part.problems as problem, i (i)}<li>{problem}</li>{/each}
                    </ul>
                  </dd>
                {/if}
              </div>
            {/each}
          </dl>
          <p class="muted">Checked in {elapsedText(checked.millis)}.</p>
        {/if}
        {#if rebuilt}
          <p role="status">
            Search index rebuilt from {rebuilt.notes.toLocaleString("en-US")} notes in {elapsedText(rebuilt.millis)}.
          </p>
        {/if}
        {#if rebuildStopped}<p role="status">Rebuilding was stopped. The search index is as it was.</p>{/if}
        {#if repairError}<p class="error" role="alert">{repairError}</p>{/if}
        <div class="actions">
          <button class="primary" onclick={() => runTask("check")} disabled={task !== null || compacting}>
            Check vault
          </button>
          <button onclick={() => runTask("rebuild")} disabled={task !== null || compacting}>
            Rebuild search index
          </button>
        </div>
      </div>
    </section>

    <section data-hush="settings-section" id="settings-about" aria-labelledby="settings-about-h">
      <h2 id="settings-about-h" tabindex="-1"><span class="num" aria-hidden="true">08</span>About</h2>
      <div class="card">
        <h3>Hush{version ? ` ${version}` : ""}</h3>
        <p class="muted">Private notes in an encrypted vault.</p>
      </div>
      <div class="card">
        <h3>Licences</h3>
        <p class="muted">
          Hush is built on open-source libraries, fonts and an embedding model, and on Windows it also ships
          Microsoft's DirectML and WebView2 loader. Their licences and copyright notices come with the app, in
          THIRD_PARTY_NOTICES.md.
        </p>
        {#if noticesError}<p class="error" role="alert">{noticesError}</p>{/if}
        {#if showNotices && notices !== null}
          {#if families.length}
            <table class="families">
              <caption class="muted">Licences used, by number of packages</caption>
              <thead><tr><th scope="col">Licence</th><th scope="col">Rust crates</th><th scope="col">npm packages</th></tr></thead>
              <tbody>
                {#each families as f (f.licence)}
                  <tr><th scope="row">{f.licence}</th><td>{f.rust}</td><td>{f.npm}</td></tr>
                {/each}
              </tbody>
            </table>
          {/if}
          <!-- Plain text: the notices are licence texts, not content to render. Focusable so
               the keyboard can scroll it. -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <pre class="notices" tabindex="0" aria-label="Third-party notices">{notices}</pre>
        {/if}
        <div class="actions">
          <button type="button" aria-expanded={showNotices} onclick={toggleNotices}>
            {showNotices ? "Hide third-party notices" : "Show third-party notices"}
          </button>
        </div>
      </div>
    </section>
  </div>
</div>
</div>

<!-- Modal, so nothing else is clicked while the vault is held; Escape doesn't close it. -->
<dialog data-hush="dialog"
  class="compacting"
  bind:this={compactDialog}
  aria-labelledby="compacting-title"
  aria-busy="true"
  oncancel={(e) => e.preventDefault()}
>
  <h2 id="compacting-title">Compacting the vault…</h2>
  <p class="elapsed" role="timer" aria-live="off">{elapsedText(compactNow - compactStarted)}</p>
  <p class="muted">
    This can take several minutes on a large vault. The vault won't lock in the meantime. If Hush is closed, the
    vault stays as it was.
  </p>
</dialog>

<!-- As above; Stop is the only thing in it. -->
<dialog data-hush="dialog"
  class="compacting"
  bind:this={taskDialog}
  aria-labelledby="task-title"
  aria-busy="true"
  oncancel={(e) => e.preventDefault()}
>
  <h2 id="task-title">{task === "rebuild" ? "Rebuilding the search index…" : "Checking the vault…"}</h2>
  <p class="elapsed" role="timer" aria-live="off">{elapsedText(taskNow - taskStarted)}</p>
  <p role="status">{task === "rebuild" ? rebuildStepText(rebuildProgress) : checkStepText(checkProgress)}</p>
  <p class="muted">
    {#if task === "rebuild"}
      The vault won't lock in the meantime. If it is stopped or Hush is closed, the search index stays as it was.
    {:else}
      The vault won't lock in the meantime. Nothing in the vault is changed. A step without a count can take many
      minutes on a large vault.
    {/if}
  </p>
  <div class="actions centre">
    <button onclick={stopTask} disabled={taskStopping}>{taskStopping ? "Stopping…" : "Stop"}</button>
  </div>
</dialog>

<style>
  /* The menu stacks above the sections when the page is narrow (sidebars open). */
  .frame {
    container-type: inline-size;
  }

  .settings {
    max-width: 820px;
    margin: 0 auto;
    display: grid;
    grid-template-columns: 168px minmax(0, 1fr);
    gap: 32px;
    align-items: start;
  }

  .menu {
    position: sticky;
    top: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  h1 {
    margin: 0;
    font-size: var(--fs-3xl);
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .menu ul {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .menu a {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 6px 10px;
    border-left: 2px solid transparent;
    border-radius: 0 var(--radius-md) var(--radius-md) 0;
    color: var(--text-2);
    font-size: var(--fs-md);
    text-decoration: none;
  }

  .menu a:hover {
    background: var(--hover);
    color: var(--text);
  }

  .menu a[aria-current="true"] {
    border-left-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    font-weight: 600;
  }

  .num {
    font-family: var(--mono);
    font-size: var(--fs-xs);
    font-weight: 400;
    color: var(--muted);
  }

  .menu a[aria-current="true"] .num {
    color: inherit;
  }

  .sections {
    display: flex;
    flex-direction: column;
    gap: 36px;
    min-width: 0;
  }

  .sections > section {
    display: flex;
    flex-direction: column;
    gap: 14px;
    scroll-margin-top: 16px;
  }

  h2 {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 0;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--border-strong);
    font-size: var(--fs-md);
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  h2:focus {
    outline: none;
  }

  h2 .num {
    letter-spacing: 0;
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 20px;
  }

  .card > .segmented {
    align-self: flex-start;
  }

  h3 {
    margin: 0;
    font-size: var(--fs-lg);
    font-weight: 600;
  }

  label > input {
    min-height: 36px;
    border-radius: var(--radius-lg);
  }

  .new-passphrase {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .check {
    flex-direction: row;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-md);
    color: var(--text);
  }

  h4 {
    margin: 8px 0 0;
    font-size: var(--fs-md);
    font-weight: 600;
  }

  .words {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    max-height: 220px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .words li {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px 4px 2px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    font-size: var(--fs-md);
    overflow-wrap: anywhere;
  }

  .words button {
    padding: 4px;
  }

  .check.sub {
    padding-left: 24px;
  }

  p {
    margin: 0;
    font-size: var(--fs-md);
  }

  .actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 12px;
  }

  .actions.start {
    justify-content: flex-start;
    flex-wrap: wrap;
    gap: 8px;
  }

  .custom-theme {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 6px;
    padding-top: 14px;
    border-top: 1px solid var(--border);
  }

  .custom-theme p {
    margin: 0;
  }

  .custom-theme code {
    overflow-wrap: anywhere;
  }

  .custom-theme code.nowrap {
    white-space: nowrap;
  }

  .sizes {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
    margin: 0;
  }

  .sizes div {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .sizes dt {
    font-size: var(--fs-sm);
    color: var(--muted);
  }

  .sizes dd {
    margin: 0;
    font-size: var(--fs-lg);
    font-variant-numeric: tabular-nums;
  }

  .parts {
    display: grid;
    gap: 8px;
    margin: 12px 0;
  }

  .parts div {
    display: grid;
    grid-template-columns: minmax(0, 14em) minmax(0, 1fr);
    gap: 2px 12px;
  }

  .parts dt {
    color: var(--muted);
  }

  .parts dd {
    margin: 0;
  }

  .parts .problems {
    grid-column: 1 / -1;
    font-family: var(--mono);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }

  .parts ul {
    margin: 4px 0 0;
    padding-left: 18px;
  }

  .actions.centre {
    justify-content: center;
    margin-top: 16px;
  }

  dialog.compacting {
    width: calc(100% - 32px);
    max-width: 420px;
    padding: 24px;
    border: 1px solid var(--border);
    border-radius: var(--radius-2xl);
    background: var(--raised);
    color: var(--text);
    box-shadow: var(--shadow);
    text-align: center;
  }

  /* Focused only because nothing in it can be; no ring around the whole box. */
  dialog.compacting:focus {
    outline: none;
  }

  dialog.compacting::backdrop {
    background: var(--scrim);
  }

  dialog.compacting h2 {
    display: block;
    margin: 0;
    padding: 0;
    border: 0;
    font-size: var(--fs-xl);
    font-weight: 600;
    letter-spacing: normal;
    text-transform: none;
  }

  dialog.compacting .elapsed {
    margin: 12px 0;
    font-family: var(--mono);
    font-size: var(--fs-5xl);
    font-variant-numeric: tabular-nums;
  }

  .families {
    border-collapse: collapse;
    font-size: var(--fs-md);
    font-variant-numeric: tabular-nums;
  }

  .families caption {
    text-align: left;
    padding-bottom: 6px;
    font-size: var(--fs-sm);
  }

  .families th,
  .families td {
    padding: 4px 16px 4px 0;
    border-bottom: 1px solid var(--border);
    text-align: right;
  }

  .families th[scope="row"],
  .families thead th:first-child {
    text-align: left;
    font-family: var(--mono);
    font-weight: 400;
  }

  .families thead th {
    color: var(--muted);
    font-size: var(--fs-sm);
    font-weight: 500;
  }

  .notices {
    max-height: 420px;
    margin: 0;
    padding: 12px 14px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg);
    color: var(--text-2);
    font-family: var(--mono);
    font-size: var(--fs-sm);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  @container (max-width: 640px) {
    .sizes {
      grid-template-columns: minmax(0, 1fr);
    }

    .settings {
      grid-template-columns: minmax(0, 1fr);
      gap: 20px;
    }

    .menu {
      /* Flush with the top of the workspace page, whose padding is 32px. */
      top: -32px;
      z-index: 1;
      margin: -32px -16px 0;
      padding: 16px 16px 8px;
      background: var(--bg);
      border-bottom: 1px solid var(--border);
    }

    .menu ul {
      flex-direction: row;
      flex-wrap: wrap;
      gap: 4px;
    }

    .menu a {
      border-left: 0;
      border-bottom: 2px solid transparent;
      border-radius: var(--radius-md) var(--radius-md) 0 0;
    }

    .menu a[aria-current="true"] {
      border-bottom-color: var(--accent);
    }

    /* Below the menu bar when something else scrolls a section into view. */
    .sections > section {
      scroll-margin-top: 140px;
    }
  }
</style>
