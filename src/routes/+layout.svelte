<script lang="ts">
  import { onMount } from "svelte";
  import { isTauri } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { api } from "$lib/api";
  import { exitHint, HINT_MS, isFullscreenKey, isMac } from "$lib/fullscreen";
  import ThemeKeep from "$lib/ThemeKeep.svelte";
  import { startUserTheme } from "$lib/userTheme.svelte";
  import "../app.css";

  let { children } = $props();

  // The window starts hidden, so nobody sees it empty or at the wrong size (#239). Not
  // after an animation frame: a hidden webview may not run any.
  onMount(() => {
    if (isTauri()) api.windowReady().catch(() => {});
    // The kept custom theme, on every screen (#262). Locking loads the page again, so
    // this runs then too.
    void startUserTheme();
  });

  // Full screen (#266): F11, Ctrl+Cmd+F on a Mac, on every screen, the Unlock screen
  // included. Esc does not leave it, as in a browser, so Esc stays free for menus and
  // reading mode. The window state plugin doesn't keep it: the next start is a normal window.
  const mac = isMac();
  let hint = $state(false);
  let hintTimer: ReturnType<typeof setTimeout> | undefined;
  let switching = false;

  async function toggleFullscreen() {
    if (switching || !isTauri()) return;
    switching = true;
    try {
      const win = getCurrentWindow();
      const on = !(await win.isFullscreen());
      await win.setFullscreen(on);
      clearTimeout(hintTimer);
      hint = on;
      if (on) hintTimer = setTimeout(() => (hint = false), HINT_MS);
    } catch {
      // Nothing to show: the window simply stays as it is.
    } finally {
      switching = false;
    }
  }

  // Capture phase, so the editor never sees the key.
  function onkeydown(e: KeyboardEvent) {
    if (!isFullscreenKey(e, mac)) return;
    e.preventDefault();
    e.stopPropagation();
    if (!e.repeat) void toggleFullscreen();
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

{@render children()}
<ThemeKeep />
{#if hint}
  <p class="fullscreen-hint" data-hush="fullscreen-hint" role="status">{exitHint(mac)}</p>
{/if}

<style>
  .fullscreen-hint {
    position: fixed;
    top: 16px;
    left: 50%;
    z-index: 1000;
    margin: 0;
    padding: 8px 14px;
    transform: translateX(-50%);
    border-radius: var(--radius-lg);
    background: var(--raised);
    box-shadow: var(--shadow);
    color: var(--text);
    font-size: var(--fs-md);
    pointer-events: none;
    /* HINT_MS in fullscreen.ts. */
    animation: hint 2s ease forwards;
  }

  @keyframes hint {
    0% {
      opacity: 0;
    }
    15%,
    75% {
      opacity: 1;
    }
    100% {
      opacity: 0;
    }
  }
</style>
