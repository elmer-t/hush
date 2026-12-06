// Safe mode in the page (#255). The flag itself lives in the app's config and is enforced
// in Rust; this is what the Settings switch and the top-bar marker share.
//
// Switching reloads the page, because its Content-Security-Policy was fixed when it loaded.
// The reload puts the workspace back in the note view, so the wish to return to
// Settings → Security is kept for the next page in sessionStorage: it holds no note data
// and is gone when the window closes.
import { api } from "$lib/api";

export const SECURITY_SECTION = "settings-security";
const RETURN_KEY = "hush.safeMode.return";

function session(): Storage | null {
  try {
    return typeof sessionStorage === "undefined" ? null : sessionStorage;
  } catch {
    return null;
  }
}

/** True once after a switch of safe mode reloaded the page: Settings → Security is shown again. */
export function returnsToSecurity(): boolean {
  const store = session();
  try {
    const wanted = store?.getItem(RETURN_KEY) === "1";
    store?.removeItem(RETURN_KEY);
    return wanted;
  } catch {
    return false;
  }
}

/**
 * Sets safe mode to `on` after `save` has stored pending edits; resolves to whether it is on
 * afterwards. Turning it off asks the user first, in a native dialog, and they can say no.
 * When the state changes, the app reloads this page before or soon after this resolves.
 */
export async function switchSafeMode(on: boolean, save: () => Promise<void>): Promise<boolean> {
  await save();
  // What it is now: asking for the same again changes nothing, so no reload comes.
  const before = await api.safeMode();
  const store = session();
  try {
    store?.setItem(RETURN_KEY, "1");
  } catch {
    // Without it the reload lands in the note view.
  }
  let now: boolean;
  try {
    now = await api.setSafeMode(on);
  } catch (e) {
    forget(store);
    throw e;
  }
  // Declined, or nothing to change: no reload comes.
  if (now === before) forget(store);
  return now;
}

function forget(store: Storage | null) {
  try {
    store?.removeItem(RETURN_KEY);
  } catch {
    // Nothing to forget.
  }
}
