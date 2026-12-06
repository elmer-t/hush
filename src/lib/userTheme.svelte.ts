// The custom theme in the page (#256): a style file of the user's own, read through the
// app (`read_theme`) and added as one <style> element, last in <head> and outside any
// cascade layer, so it wins over the app's own styles (docs/theming.md). Only while safe
// mode is off. It is there from the start of the app, the Unlock screen included (#262):
// the page's policy loads nothing from the internet in either state, so a theme has no
// way to send anything out. Fonts and images come embedded in the text (`theme_files.rs`).
//
// A theme can hide or break anything, this module's own question included. So a theme
// that is chosen or reloaded is on trial: unless the user keeps it within 15 seconds it is
// removed again. The countdown runs here, where CSS cannot reach it.
import { api, errorMessage } from "$lib/api";
import { onSafeModeChange } from "$lib/safeMode";
import { themeChanged } from "$lib/theme";

export const STYLE_ID = "hush-user-theme";
export const KEEP_SECONDS = 15;

export type ThemeTrial = {
  name: string;
  /** Hosts the theme's text names. Hush loads nothing from them; the question says so. A hint, see `remoteHosts`. */
  hosts: string[];
  secondsLeft: number;
};

export const userTheme = $state<{
  /** The theme in the page now, on trial or kept. */
  applied: string | null;
  /** Set while the keep question is open. */
  trial: ThemeTrial | null;
  /** Why the stored theme was not applied at the start; shown once. */
  notice: string;
}>({ applied: null, trial: null, notice: "" });

/** A base on a scheme no theme URL has: `https:host/x` against an `https:` base would read as a path. */
const BASE = "ftp://local.invalid/";
/** A comment, a quoted string, or a `url(` with an unquoted value: the places a URL can be. */
const CSS_VALUE = /\/\*[\s\S]*?(?:\*\/|$)|"((?:[^"\\\n]|\\[\s\S])*)"|'((?:[^'\\\n]|\\[\s\S])*)'|url\(\s*([^"')\s][^)]*)\)/gi;

/**
 * The hosts `css` refers to: every `url(…)` and every quoted string (`@import "…"`,
 * `image-set("…")`) that is an `http:`, `https:` or `//host` URL, read the way a browser
 * reads a URL. Sorted. Comments and `data:` URLs name nothing. This reads the text, not the
 * CSS: a theme can write a URL so that it is missed here (CSS escapes, for one), so an
 * empty answer is no promise.
 */
export function remoteHosts(css: string): string[] {
  const hosts = new Set<string>();
  for (const match of css.matchAll(CSS_VALUE)) {
    const value = (match[1] ?? match[2] ?? match[3])?.trim();
    if (value === undefined || !/^(?:https?:|\/\/)/i.test(value)) continue;
    try {
      const host = new URL(value, BASE).host;
      if (host && host !== "local.invalid") hosts.add(host);
    } catch {
      // Not a URL a browser would load.
    }
  }
  return [...hosts].sort();
}

let ticker: ReturnType<typeof setInterval> | null = null;
let deadline = 0;
/** Counts trials, so an answer that arrives late is not taken for the trial that followed. */
let trials = 0;

function stopCountdown() {
  if (ticker !== null) clearInterval(ticker);
  ticker = null;
}

function endTrial() {
  stopCountdown();
  userTheme.trial = null;
}

/** Puts `css` in the page as the theme, or takes the theme out (`null`), and tells the app. */
function show(name: string | null, css: string | null) {
  const had = document.getElementById(STYLE_ID);
  if (css === null && !had) {
    userTheme.applied = null;
    return;
  }
  had?.remove();
  if (css !== null) {
    const style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = css;
    // Last in <head>: after the app's stylesheets and after anything CodeMirror added.
    document.head.append(style);
  }
  userTheme.applied = name;
  // The graph, the diagrams and the window's background copy token values.
  themeChanged();
}

/**
 * At the start of the app: applies the theme that was kept before. Nothing is applied while safe mode
 * is on, or while the choice is paused (safe mode was on since it was kept). A theme that
 * can no longer be read is dropped, with a notice.
 */
export async function startUserTheme(): Promise<void> {
  let state;
  try {
    state = await api.themeState();
  } catch {
    return;
  }
  const name = state?.chosen;
  if (!state || state.safeMode !== false || !name || state.paused) return;
  try {
    show(name, await api.readTheme(name));
  } catch (e) {
    userTheme.notice = `The theme “${name}” was not loaded: ${errorMessage(e)}. Hush is using no custom theme.`;
    await api.keepTheme(null).catch(() => {});
  }
}

/**
 * Applies theme `name` on trial and opens the keep question. Rejects, changing nothing,
 * when the theme cannot be read.
 */
export async function tryTheme(name: string): Promise<void> {
  const css = await api.readTheme(name);
  endTrial();
  trials++;
  show(name, css);
  deadline = Date.now() + KEEP_SECONDS * 1000;
  userTheme.trial = { name, hosts: remoteHosts(css), secondsLeft: KEEP_SECONDS };
  ticker = setInterval(() => {
    const left = Math.ceil((deadline - Date.now()) / 1000);
    if (left > 0) {
      if (userTheme.trial) userTheme.trial.secondsLeft = left;
      return;
    }
    // Nobody is waiting for this one: say here if the choice could not be stored.
    chooseNoTheme().catch((e) => {
      userTheme.notice = `The theme was removed, but Hush could not store that: ${errorMessage(e)}. Choose None in Settings → General → Theme.`;
    });
  }, 250);
}

/**
 * The answer "keep": the theme on trial stays and is applied again at the next start.
 * The countdown stops when the answer is given, not when it has been stored, so the two
 * cannot cross. If it cannot be stored the theme is removed, and this rejects.
 */
export async function keepTheme(): Promise<void> {
  const name = userTheme.trial?.name;
  if (!name) return;
  const trial = trials;
  stopCountdown();
  try {
    await api.keepTheme(name);
  } catch (e) {
    // Applied but not stored would be a theme without a record: take it out again.
    if (trial === trials) {
      endTrial();
      show(null, null);
    }
    throw e;
  }
  // Another theme may have gone on trial meanwhile: its question stays open.
  if (trial === trials) endTrial();
}

/**
 * Removes the theme and stores that there is none: the answer "no", no answer in time, and
 * the choice None. The page comes first, so the theme is gone even if storing fails; this
 * then rejects, and the choice stored before stays stored.
 */
export async function chooseNoTheme(): Promise<void> {
  endTrial();
  trials++;
  show(null, null);
  await api.keepTheme(null);
}

/** Takes the theme out of the page; the stored choice stays. For safe mode going on. */
export function stopUserTheme() {
  endTrial();
  trials++;
  userTheme.notice = "";
  show(null, null);
}

// Safe mode going on unloads the theme at once, without loading the page again (#262). The
// app has paused the stored choice by then, so going off again does not bring it back.
onSafeModeChange((on) => {
  if (on) stopUserTheme();
});
