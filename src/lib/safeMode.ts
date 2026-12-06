// Safe mode in the page (#255). The flag itself lives in the app's config and is enforced
// in Rust; this is what the Settings switch and the top-bar marker share.
//
// Switching changes nothing about the page's Content-Security-Policy, which is the strict
// one in both states (#262), so the page stays loaded: the switch tells the listeners here
// and each one follows at once (the marker shows or hides, gated features unload).
import { api } from "$lib/api";

export const SECURITY_SECTION = "settings-security";

const listeners = new Set<(on: boolean) => void>();

/** Calls `listener` with the new state each time a switch here changed it. Returns the unsubscribe. */
export function onSafeModeChange(listener: (on: boolean) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Sets safe mode to `on`; resolves to whether it is on afterwards. Turning it off asks the
 * user first, in a native dialog, and they can say no: then nothing changes and nobody is told.
 */
export async function switchSafeMode(on: boolean): Promise<boolean> {
  const before = await api.safeMode();
  const now = await api.setSafeMode(on);
  if (now !== before) for (const listener of [...listeners]) listener(now);
  return now;
}
