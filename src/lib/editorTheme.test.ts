import { describe, expect, it } from "vitest";
import { editorTheme, READING } from "$lib/editorTheme";
import { baseRules, hasLiteral, literalColors, rulesOf } from "$lib/testing/cmBase";

// The editor audit (#254): CodeMirror ships default colours for a light and a dark editor.
// Hush's editor always has the light class, and its colours must come from the theme's
// tokens in both schemes. So for every default rule that sets a colour, the theme for both
// modes (`editorTheme`) has a rule with the same selector, which is then at least as
// specific and comes later, that sets the same property from tokens.

/** Properties of ours that replace `property` of CodeMirror's. */
function covering(property: string): string[] {
  if (property === "background") return ["background", "background-color"];
  if (property === "background-image") return ["background-image", "background"];
  const border = /^(border(?:-(?:top|right|bottom|left))?)$/.exec(property);
  if (border) return [property, `${property}-color`, "border-color"];
  if (property === "outline") return ["outline", "outline-color"];
  return [property];
}

const ours = rulesOf(editorTheme);
const defaults = baseRules().flatMap((rule) => literalColors(rule).map(([property, value]) => ({ selector: rule.selector, property, value })));

describe("CodeMirror's default colours", () => {
  it("are found in the packages", () => {
    // Selection, cursor, active line, gutters, panels, buttons, search matches, brackets, folds.
    expect(defaults.length).toBeGreaterThanOrEqual(40);
    expect(defaults.map((d) => d.selector)).toContain("&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground");
  });

  it.each(defaults)("$selector { $property: $value } is replaced from tokens", ({ selector, property }) => {
    const values = ours
      .filter((rule) => rule.selector === selector)
      .flatMap((rule) => covering(property).map((p) => rule.declarations.get(p)))
      .filter((v): v is string => v !== undefined);
    expect(values.length, `no rule "${selector}" sets ${covering(property).join(" or ")}`).toBeGreaterThan(0);
    for (const value of values) expect(hasLiteral(value), value).toBe(false);
  });
});

describe("the editor's own themes", () => {
  it("hold no colour of their own", () => {
    for (const rule of ours) for (const [property, value] of rule.declarations) expect(hasLiteral(value), `${rule.selector} { ${property}: ${value} }`).toBe(false);
  });
});

describe("reading mode's column (#266)", () => {
  const rule = ours.find((r) => r.selector === READING);

  it("is capped at --reading-width and centred", () => {
    expect(rule?.declarations.get("max-width")).toBe("var(--reading-width)");
    expect(rule?.declarations.get("margin-left")).toBe("auto");
    expect(rule?.declarations.get("margin-right")).toBe("auto");
  });

  it("is stronger than the modes' own .cm-content rules, which are two classes", () => {
    // `[data-reading] .ͼx .cm-content`: an attribute and two classes.
    expect(READING.startsWith("[data-reading] & ")).toBe(true);
  });
});
