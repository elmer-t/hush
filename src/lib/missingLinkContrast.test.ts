import { describe, expect, it } from "vitest";
import { contrast, THEMES, tokens } from "$lib/testing/contrast";

// A link to a note that does not exist (#322) is dimmed, not faint: `--link-missing` reaches
// WCAG AA (4.5:1) on every background a note's text is drawn on, and is not the colour of a
// link to a note that exists. Selected text is held to the same in selectionContrast.test.ts.
// In a `==highlight==` the link takes the highlight's text colour instead (`livePreview.ts`),
// because there even `--accent` stays under 4.5:1 in the dark theme.

// The page, a card, a code block's page and a side panel.
const BACKGROUNDS = ["--bg", "--surface", "--code", "--panel"];

describe.each(THEMES)("a link to a missing note in the %s theme", (_, selector) => {
  const theme = tokens(selector);
  const colour = theme.get("--link-missing");

  it("has a colour of its own, dimmer than a link to a note that exists", () => {
    expect(colour).toBeDefined();
    const accent = theme.get("--accent")!;
    expect(colour).not.toBe(accent);
    expect(contrast(colour!, theme.get("--bg")!)).toBeLessThan(contrast(accent, theme.get("--bg")!));
  });

  it.each(BACKGROUNDS)("reaches 4.5:1 on %s", (name) => {
    const background = theme.get(name);
    expect(background, name).toBeDefined();
    expect(contrast(colour!, background!)).toBeGreaterThanOrEqual(4.5);
  });

  it("reads well in a highlight, where it takes the highlight's text colour", () => {
    expect(contrast(theme.get("--highlight-text")!, theme.get("--highlight")!)).toBeGreaterThanOrEqual(4.5);
  });
});
