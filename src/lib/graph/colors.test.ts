import { describe, expect, it } from "vitest";
import { colorSlot, PALETTE_SIZE } from "$lib/graph/colors";
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";

describe("colorSlot", () => {
  it("has no slot for no value", () => {
    expect(colorSlot(null)).toBeNull();
    expect(colorSlot(undefined)).toBeNull();
    expect(colorSlot("")).toBeNull();
  });

  it("keeps a value in its slot, within the palette", () => {
    for (const value of ["/", "docs", "docs/sub", "alpha", "Topic"]) {
      const slot = colorSlot(value)!;
      expect(slot).toBe(colorSlot(value));
      expect(slot).toBeGreaterThanOrEqual(0);
      expect(slot).toBeLessThan(PALETTE_SIZE);
    }
    // The slots of the palette before it moved to tokens (#254): a folder keeps its colour.
    expect([colorSlot("/"), colorSlot("docs"), colorSlot("alpha")]).toEqual([2, 6, 11]);
  });
});

describe("the graph palette in app.css", () => {
  const css: string = readFileSync(new URL("../../app.css", import.meta.url), "utf8");
  const block = (selector: string) => {
    const start = css.indexOf(selector);
    return css.slice(css.indexOf("{", start) + 1, css.indexOf("}", start));
  };
  const palette = (selector: string) => new Map([...block(selector).matchAll(/(--(?:graph-[a-z0-9]+|bg)):\s*(#[0-9a-f]{6});/g)].map((m) => [m[1], m[2]]));
  const luminance = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((i) => {
      const c = parseInt(hex.slice(i, i + 2), 16) / 255;
      return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const contrast = (a: string, b: string) => {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  };

  it.each([[":root {"], [':root[data-theme="dark"]']])("has twelve colours and one for no value in %s", (selector) => {
    const tokens = palette(selector);
    for (let i = 1; i <= PALETTE_SIZE; i++) expect(tokens.has(`--graph-${i}`), `--graph-${i}`).toBe(true);
    expect(tokens.has("--graph-none")).toBe(true);
  });

  it("stands out from the dark page: every dark colour reaches 3:1 on --bg", () => {
    const tokens = palette(':root[data-theme="dark"]');
    const bg = tokens.get("--bg")!;
    for (const [name, value] of tokens) if (name !== "--bg") expect(contrast(value, bg), name).toBeGreaterThanOrEqual(3);
  });
});
