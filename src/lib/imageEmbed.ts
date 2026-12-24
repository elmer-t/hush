import type { MarkdownConfig } from "@lezer/markdown";

/**
 * Images in notes (#324): `![[name.png]]`, Obsidian's embed, names an image stored in the
 * vault. The rules are those of `image::embed_name` in Rust (`src-tauri/src/image.rs`),
 * which decides what a note keeps alive; `imageEmbed.test.ts` holds the same table of inputs.
 */

/** The endings an image embed may have, lowercase: the four formats Hush stores. */
export const IMAGE_EXTENSIONS: readonly string[] = ["jpg", "jpeg", "png", "gif", "webp"];

/**
 * `text` without white space at its ends, as `image::is_space` trims it in Rust: what
 * JavaScript calls white space (the byte order mark included), and U+0085, which it does not.
 */
const trimName = (text: string) => text.replace(/^[\s\u0085]+|[\s\u0085]+$/g, "");

/** An image embed found in some text. Offsets are into that text. */
export type ImageEmbed = {
  from: number;
  to: number;
  /** The image's name as written: no folder, no `|size`, no `#heading`. */
  name: string;
};

/**
 * The image an embed names, given the text between `![[` and `]]`; null when the embed is
 * not an image (an embedded note, a PDF) and stays text. A part after `|` or `#` is ignored
 * (`a.png|300`), and so is a folder before the name (`attachments/a.png`). In a table the
 * `|` is written `\\|`; that backslash is not part of the name.
 */
export function embedName(inner: string): string | null {
  const target = inner.split(/[|#]/)[0].replace(/\\+$/, "");
  const name = trimName(target.split(/[\\/]/).pop()!);
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || !trimName(name.slice(0, dot))) return null;
  return IMAGE_EXTENSIONS.includes(name.slice(dot + 1).toLowerCase()) ? name : null;
}

/**
 * The `![[name.png]]` starting at `pos` in `src`, read like a wikilink: no brackets or line
 * breaks inside. Null for anything else, also for an embed that is not an image. Shared by
 * the markdown-it rule (tables) and the Lezer extension (the Live editor).
 */
export function parseImageEmbed(src: string, pos: number): ImageEmbed | null {
  if (!src.startsWith("![[", pos)) return null;
  const end = src.indexOf("]]", pos + 3);
  if (end < 0) return null;
  const inner = src.slice(pos + 3, end);
  if (/[[\]\n]/.test(inner)) return null;
  const name = embedName(inner);
  return name === null ? null : { from: pos, to: end + 2, name };
}

/** How names are compared: without regard to case, like `image::name_key`. */
export const nameKey = (name: string) => name.toLowerCase();

/**
 * The Lezer markdown extension for the Live editor: an `ImageEmbed` node over each image
 * embed. Other embeds get no node and stay text. Its name is found again with
 * `parseImageEmbed` on the node's text.
 */
export const imageEmbedMarkdown: MarkdownConfig = {
  defineNodes: ["ImageEmbed"],
  parseInline: [
    {
      name: "ImageEmbed",
      before: "Image",
      parse(cx, next, pos) {
        if (next !== 0x21) return -1;
        const embed = parseImageEmbed(cx.text, pos - cx.offset);
        if (!embed) return -1;
        return cx.addElement(cx.elt("ImageEmbed", pos, embed.to + cx.offset));
      },
    },
  ],
};
