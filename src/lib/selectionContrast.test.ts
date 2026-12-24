import { describe, expect, it } from "vitest";
// @ts-expect-error type error without @types/node package
import { readdirSync, readFileSync } from "node:fs";
import { contrast, css, THEMES, tokens } from "$lib/testing/contrast";

// Selected text (#245): every text colour the editor can show reaches WCAG AA (4.5:1) on the
// selection background, in both themes. Computed from the tokens in app.css.

// Body text, links, code and the callout titles (`--callout-color` is one of the last six).
const TEXT = ["--text", "--text-2", "--muted", "--accent", "--link-missing", "--callout-blue", "--callout-purple", "--ok", "--warn", "--danger"];

describe("contrast", () => {
  it("computes the WCAG ratio", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
  });
});

describe.each(THEMES)("selected text in the %s theme", (_, selector) => {
  const theme = tokens(selector);
  const background = theme.get("--text-selection");
  const colours = [...TEXT, ...[...theme.keys()].filter((k) => k.startsWith("--syn-"))];

  it("has a selection colour of its own, apart from selected rows", () => {
    expect(background).toBeDefined();
    expect(background).not.toBe(theme.get("--selection"));
    // The list above and the five code colours.
    expect(colours.length).toBe(TEXT.length + 5);
  });

  it.each(colours)("%s reaches 4.5:1 on the selection", (name) => {
    const colour = theme.get(name);
    expect(colour, name).toBeDefined();
    expect(contrast(colour!, background!)).toBeGreaterThanOrEqual(4.5);
  });
});

// The line under a misspelled word (#319) is not text: 3:1 (WCAG 1.4.11) on what can be behind it.
// On the current find match it has the match's text colour instead (spellCheck.ts).
describe.each([
  ["light", ":root {"],
  ["dark", ':root[data-theme="dark"]'],
])("the line under a misspelled word in the %s theme", (_, selector) => {
  const theme = tokens(selector);
  it.each(["--bg", "--surface", "--code", "--text-selection", "--mark", "--highlight"])("reaches 3:1 on %s", (name) => {
    expect(contrast(theme.get("--misspelled")!, theme.get(name)!)).toBeGreaterThanOrEqual(3);
  });
  it("has a match's text colour that reaches 3:1 on the current match", () => {
    expect(contrast(theme.get("--mark-current-text")!, theme.get("--mark-current")!)).toBeGreaterThanOrEqual(3);
  });
});

// Outside the editor the selection keeps each text's own colour. Text in an inverse colour
// (light on a filled element in the light theme, dark in the dark theme) has no contrast on
// the selection colour, so the rules that use one must keep their text from being selected.
describe("text in an inverse colour", () => {
  const INVERSE = /(?<![-\w])color:\s*var\(--(accent-text|danger-text|bg)\)/;
  const lib = new URL("./", import.meta.url);
  const sources: [string, string][] = [
    ["app.css", css],
    ...(readdirSync(lib) as string[])
      .filter((name) => name.endsWith(".svelte"))
      .map((name): [string, string] => [name, readFileSync(new URL(name, lib), "utf8")]),
  ];
  const rules = sources.flatMap(([file, text]) =>
    [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      .filter((m) => INVERSE.test(m[2]))
      .map((m) => ({ rule: `${file}: ${m[1].trim().split("\n").pop()!.trim()}`, body: m[2] })),
  );

  it("is found in the rules this test knows of", () => {
    expect(rules.length).toBeGreaterThanOrEqual(8);
  });

  it.each(rules)("$rule can't be selected", ({ body }) => {
    expect(body).toMatch(/user-select:\s*none/);
  });
});
