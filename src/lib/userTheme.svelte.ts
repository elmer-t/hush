// The custom theme in the page (#256): a style file of the user's own, read through the
// app (`read_theme`) and added as one <style> element, last in <head> and outside any
// cascade layer, so it wins over the app's own styles (docs/theming.md). Only while safe
// mode is off, and only in the workspace: the Unlock screen never has it, because a theme
// that loads remote content could report the passphrase as it is typed.
//
// A theme can hide or break anything, this module's own question included. So a theme
// that is chosen or reloaded is on trial: unless the user keeps it within 15 seconds it is
// removed again. The countdown runs here, where CSS cannot reach it.
import { api, errorMessage } from "$lib/api";
import { themeChanged } from "$lib/theme";

export const STYLE_ID = "hush-user-theme";
export const KEEP_SECONDS = 15;

export type ThemeTrial = {
  name: string;
  /** Hosts the theme's text names: it loads content from them. A hint, see `remoteHosts`. */
  hosts: string[];
  secondsLeft: number;
};

export const userTheme = $state<{
  /** The theme in the page now, on trial or kept. */
  applied: string | null;
  /** Set while the keep question is open. */
  trial: ThemeTrial | null;
  /** Why the stored theme was not applied after unlock; shown once. */
  notice: string;
}>({ applied: null, trial: null, notice: "" });

const REMOTE = /(?:\bhttps?:)?\/\/([a-z0-9](?:[a-z0-9.-]*[a-z0-9])?(?::\d+)?)/gi;

/**
 * The hosts `css` names in a remote URL (`https://host`, `http://host`, `//host`), sorted.
 * Comments and `data:` URLs are left out. This reads the text, not the CSS: a theme can
 * write a URL so that it is missed here (with escapes), so an empty answer is no promise.
 */
export function remoteHosts(css: string): string[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, " ").replace(/\bdata:[^)'"\s]*/gi, " ");
  const hosts = new Set<string>();
  for (const match of text.matchAll(REMOTE)) hosts.add(match[1].toLowerCase());
  return [...hosts].sort();
}

let ticker: ReturnType<typeof setInterval> | null = null;
let deadline = 0;

function endTrial() {
  if (ticker !== null) clearInterval(ticker);
  ticker = null;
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
 * After unlock: applies the theme that was kept before. Nothing is applied while safe mode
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
  show(name, css);
  deadline = Date.now() + KEEP_SECONDS * 1000;
  userTheme.trial = { name, hosts: remoteHosts(css), secondsLeft: KEEP_SECONDS };
  ticker = setInterval(() => {
    const left = Math.ceil((deadline - Date.now()) / 1000);
    if (left <= 0) void revertTheme();
    else if (userTheme.trial) userTheme.trial.secondsLeft = left;
  }, 250);
}

/** The answer "keep": the theme on trial stays and is applied again after the next unlock. */
export async function keepTheme(): Promise<void> {
  const name = userTheme.trial?.name;
  if (!name) return;
  await api.keepTheme(name);
  endTrial();
}

/** The answer "no", or no answer in time: back to no theme. */
export async function revertTheme(): Promise<void> {
  await chooseNoTheme();
}

/** Removes the theme and stores that there is none. */
export async function chooseNoTheme(): Promise<void> {
  endTrial();
  show(null, null);
  await api.keepTheme(null);
}

/** On leaving the workspace: the theme goes out of the page; the stored choice stays. */
export function stopUserTheme() {
  endTrial();
  userTheme.notice = "";
  show(null, null);
}
