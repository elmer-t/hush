import { describe, expect, it } from "vitest";
// @ts-expect-error type error without @types/node package
import { readdirSync, readFileSync } from "node:fs";

// Every colour comes from a token (#254): a colour written anywhere else in `src/` is one a
// theme cannot change. The tokens are the custom properties declared in app.css.

const SRC = new URL("../", import.meta.url);
/** Not the app: tests, the browser-check harnesses, and the module that parses colour text. */
const SKIP = /\.test\.ts$|^lib\/checks\/|^lib\/testing\/|^lib\/color\.ts$/;

function files(dir = ""): string[] {
  return (readdirSync(new URL(dir, SRC), { withFileTypes: true }) as { name: string; isDirectory(): boolean }[]).flatMap((entry) =>
    entry.isDirectory() ? files(`${dir}${entry.name}/`) : /\.(svelte|ts|css|html)$/.test(entry.name) ? [`${dir}${entry.name}`] : [],
  );
}

/** Comments say things like "(#254)"; they are not code. Line numbers are kept. */
const withoutComments = (text: string) =>
  text
    .replace(/\/\*[\s\S]*?\*\/|<!--[\s\S]*?-->/g, (c) => c.replace(/[^\n]/g, " "))
    .replace(/(^|[^:"'`])\/\/.*$/gm, "$1");

const HEX = /(?<![\w&])#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})\b/i;
const FUNCTION = /\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(/i;
const NAMED =
  /(?:color|background|border(?:-[a-z]+)*|outline|fill|stroke|box-shadow|caret-color)"?\s*:\s*"?[^;"]*\b(?:white|black|red|green|blue|yellow|orange|purple|pink|gr[ae]y|silver)\b/i;

/** The lines of `text` that hold a colour literal, as `line: text`. */
export function literals(file: string, text: string): string[] {
  return withoutComments(text)
    .split("\n")
    .map((line, i) => ({ line, n: i + 1 }))
    .filter(({ line }) => !(file === "app.css" && /^\s*--[\w-]+\s*:/.test(line)))
    .filter(({ line }) => HEX.test(line) || FUNCTION.test(line) || NAMED.test(line))
    .map(({ line, n }) => `${file}:${n}: ${line.trim()}`);
}

describe("the check itself", () => {
  it.each([
    ["a.svelte", "  color: #7a2b3a;"],
    ["a.svelte", "  border: 1px solid #ccc;"],
    ["a.ts", 'const c = "rgba(0, 0, 0, 0.5)";'],
    ["a.ts", '  ".cm-x": { backgroundColor: "white" },'],
    ["a.svelte", "  background: oklch(0.6 0.1 20);"],
    ["app.css", ".x { color: #fff; }"],
  ])("finds the literal in %s: %s", (file, line) => {
    expect(literals(file, line).length).toBe(1);
  });

  it.each([
    ["app.css", "  --accent: #7a2b3a;"],
    ["app.css", "    --shadow: 0 2px 4px rgba(0, 0, 0, 0.4);"],
    ["a.svelte", "  color: var(--accent); /* was #7a2b3a */"],
    ["a.ts", "// Selected text (#245) and #254"],
    ["a.svelte", '<a href="#settings-general">x</a> <!-- #fff -->'],
    ["a.svelte", "  background: color-mix(in srgb, var(--text) 26%, transparent);"],
    ["a.ts", 'const entity = "&#160;";'],
  ])("accepts %s: %s", (file, line) => {
    expect(literals(file, line)).toEqual([]);
  });
});

describe("src/", () => {
  const sources = files().filter((f) => !SKIP.test(f));

  it("is read", () => {
    expect(sources.length).toBeGreaterThan(80);
    expect(sources).toContain("app.css");
    expect(sources).toContain("lib/GraphView.svelte");
  });

  it("has no colour literal outside the tokens of app.css", () => {
    const found = sources.flatMap((f) => literals(f, readFileSync(new URL(f, SRC), "utf8")));
    expect(found).toEqual([]);
  });
});
