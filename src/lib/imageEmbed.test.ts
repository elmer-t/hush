import { describe, expect, it, vi } from "vitest";
import { EditorState } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import { embedName, parseImageEmbed } from "$lib/imageEmbed";
import { liveLanguage } from "$lib/livePreview";
import { parsed } from "$lib/testing/parsed";

// The markdown sanitizer needs a DOM, which the tests don't have; it isn't what's tested here.
vi.mock("dompurify", () => ({ default: { sanitize: (html: string) => html } }));
const { renderMarkdown } = await import("$lib/markdown");

/** The same table as `an_embed_names_an_image_by_its_ending` in `src-tauri/src/image.rs`. */
const NAMES: [string, string | null][] = [
  ["a.png", "a.png"],
  ["Pasted image 20261210125831.png", "Pasted image 20261210125831.png"],
  ["photo.JPG", "photo.JPG"],
  ["photo.jpeg", "photo.jpeg"],
  ["anim.gif", "anim.gif"],
  ["pic.webp", "pic.webp"],
  ["a.png|300", "a.png"],
  ["a.png|300x200", "a.png"],
  ["a.png#section", "a.png"],
  ["dir/a.png|300", "a.png"],
  ["dir\\sub/a.png", "a.png"],
  [" a.png ", "a.png"],
  ["\u00a0a.png\u3000", "a.png"],
  ["\ufeffa.png\u0085", "a.png"],
  ["\ta.png\u2028", "a.png"],
  ["a.png\\|300", "a.png"],
  ["dir/a.png\\|300", "a.png"],
  ["a b.c.png", "a b.c.png"],
  ["Note", null],
  ["file.pdf", null],
  ["drawing.svg", null],
  ["a.png.md", null],
  [".png", null],
  ["dir/.png", null],
  ["", null],
  ["|a.png", null],
];

/** The nodes of `name` in the Live editor's syntax tree of `doc`, as their text. */
function nodes(doc: string, name: string): string[] {
  const state = parsed(EditorState.create({ doc, extensions: [liveLanguage()] }));
  const out: string[] = [];
  syntaxTree(state).iterate({ enter: (n) => void (n.name === name && out.push(doc.slice(n.from, n.to))) });
  return out;
}

describe("image embeds (#324)", () => {
  it("names an image by its ending, as the backend does", () => {
    for (const [inner, name] of NAMES) expect(embedName(inner), JSON.stringify(inner)).toBe(name);
  });

  it("finds an embed at a position", () => {
    expect(parseImageEmbed("x ![[a.png|300]] y", 2)).toEqual({ from: 2, to: 16, name: "a.png" });
    for (const src of ["[[a.png]]", "![a](a.png)", "![[a.png", "![[a\n.png]]", "![[a[1].png]]", "![[Note]]", "![[file.pdf]]"]) {
      expect(parseImageEmbed(src, 0), src).toBeNull();
    }
  });

  /** Inputs both parsers must read alike: the embeds each finds, by name. */
  const BOTH: [string, string[]][] = [
    ["![[a.png]]", ["a.png"]],
    ["text ![[a.png]] and ![[B.GIF|200]]", ["a.png", "B.GIF"]],
    ["![[Note]] ![[file.pdf]]", []],
    ["`![[a.png]]`", []],
    ["![[a.png]] [[Real note]]", ["a.png"]],
    ["[[a.png]]", []],
    ["**bold ![[a.png]]**", ["a.png"]],
    ["| a |\n|---|\n| ![[a.png]] |", ["a.png"]],
    // In a table the bar that sets the size is escaped, as in Obsidian.
    ["| a |\n|---|\n| ![[a.png\\|300]] |", ["a.png"]],
  ];

  it("is read alike by the Live editor and the table renderer", () => {
    for (const [src, names] of BOTH) {
      expect(nodes(src, "ImageEmbed").map((text) => parseImageEmbed(text, 0)?.name), src).toEqual(names);
      const html = renderMarkdown(src);
      expect([...html.matchAll(/<img data-image-embed="([^"]*)"/g)].map((m) => m[1]), src).toEqual(names);
    }
  });

  it("renders an image without a source, its name as the alt text", () => {
    expect(renderMarkdown("![[Pasted image 1.png|300]]")).toBe('<p><img data-image-embed="Pasted image 1.png" alt="Pasted image 1.png"></p>\n');
    expect(renderMarkdown('![[a"><script>.png]]')).not.toContain("<script>");
  });

  it("leaves wikilinks as they were", () => {
    expect(nodes("![[a.png]] [[Real note]]", "Wikilink")).toEqual(["[[Real note]]"]);
    expect(nodes("[[a.png]]", "Wikilink")).toEqual(["[[a.png]]"]);
    expect(nodes("![[Note]]", "Wikilink")).toEqual([]);
    expect(renderMarkdown("[[a.png]]")).toContain('class="wikilink"');
  });
});
