// Node colours for the graph: a palette of twelve from the theme's tokens (`--graph-1` …
// `--graph-12` and `--graph-none` in app.css), picked by a hash of the folder, tag or topic,
// so a value keeps its colour.
import { rgbaText, tokenColor } from "$lib/color";

export const PALETTE_SIZE = 12;

/** The palette slot (0-based) of `value`; `null` for no value (no tag, no topic). */
export function colorSlot(value: string | null | undefined): number | null {
  if (!value) return null;
  let h = 2166136261;
  for (let i = 0; i < value.length; i++) h = Math.imul(h ^ value.charCodeAt(i), 16777619);
  return (h >>> 0) % PALETTE_SIZE;
}

export type GraphPalette = {
  /** The colour of nodes without the value coloured by, and of ghost nodes. */
  none: string;
  colorOf(value: string | null | undefined): string;
};

/** The palette as the tokens are now, in the `rgba()` form the graph's renderer reads. */
export function readPalette(): GraphPalette {
  const colors = Array.from({ length: PALETTE_SIZE }, (_, i) => rgbaText(tokenColor(`--graph-${i + 1}`)));
  const none = rgbaText(tokenColor("--graph-none"));
  return {
    none,
    colorOf(value) {
      const slot = colorSlot(value);
      return slot === null ? none : colors[slot];
    },
  };
}
