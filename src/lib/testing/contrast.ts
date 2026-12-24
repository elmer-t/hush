// Test helpers only: nothing in the app imports this.
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";

// WCAG contrast between the colour tokens of app.css, for the tests that hold a text colour
// to 4.5:1 on a background (#245, #322).

export const css: string = readFileSync(new URL("../../app.css", import.meta.url), "utf8");

/** The `#rrggbb` tokens of the rule that starts at `selector`. */
export function tokens(selector: string): Map<string, string> {
  const start = css.indexOf(selector);
  if (start < 0) throw new Error(`no rule ${selector} in app.css`);
  const body = css.slice(css.indexOf("{", start) + 1, css.indexOf("}", start));
  return new Map([...body.matchAll(/(--[a-z0-9-]+):\s*(#[0-9a-f]{6})\s*;/g)].map((m) => [m[1], m[2]]));
}

/** Relative luminance of `#rrggbb` (WCAG 2.1). */
function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** The light theme and the dark one. The dark tokens are in app.css twice; theme.test.ts keeps the copies equal, so one is read. */
export const THEMES: [string, string][] = [
  ["light", ":root {"],
  ["dark", ':root[data-theme="dark"]'],
];
