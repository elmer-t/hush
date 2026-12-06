// Note content never loads anything from outside the app (#255). Until safe mode could be
// turned off, the Content-Security-Policy alone stopped a note from doing so; with safe
// mode off the policy lets styles, images and fonts in from `https:`, for custom themes.
// So what a note renders is checked here as well, in both states: an imported note must
// not be able to load a tracking image. Used as DOMPurify hooks by `markdown.ts` (images)
// and `mermaid.ts` (diagram labels and diagram styles).
import type { DOMPurify } from "dompurify";

/** A base no real URL shares: what stays on it after parsing was relative. */
const BASE = "https://local.invalid/";

/**
 * Whether loading `url` would leave the app. Local: a relative URL (it resolves to the
 * app's own files), a fragment, and `data:`. Parsed the way a browser does, so
 * `//host`, `\\host`, `/\host`, odd case and embedded whitespace are seen for what they are.
 */
export function isRemote(url: string): boolean {
  // Browsers drop tabs and line breaks from a URL, and leading spaces and control characters.
  const text = url.replace(/[\t\n\r]/g, "").replace(/^[\u0000-\u0020]+/, "");
  // Anything with a scheme is absolute. Checked here and not left to the parser, which
  // reads `https:host` as relative when the base happens to have the same scheme.
  const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(text)?.[1].toLowerCase();
  if (scheme) return scheme !== "data";
  try {
    return new URL(text, BASE).origin !== new URL(BASE).origin;
  } catch {
    // Not loadable as a URL at all: nothing to fetch, and nothing to keep either.
    return true;
  }
}

/** CSS escapes resolved (`\75 rl(` is `url(`), so a remote URL cannot hide behind them. */
function unescapeCss(css: string): string {
  return css.replace(/\\([0-9a-f]{1,6})[ \t\n\r\f]?|\\([^\n\r\f0-9a-f])/gi, (_, hex: string | undefined, char: string | undefined) => {
    if (char !== undefined) return char;
    const code = parseInt(hex!, 16);
    return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : "\ufffd";
  });
}

/** `url(…)` with any quoting; the last alternative also ends an unclosed one. */
const URL_TOKEN = /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*(?:\)|$)/gi;
/** `@import "…"` or `@import url(…)`, up to the end of the rule. */
const IMPORT_RULE = /@import\b[^;]*(?:;|$)/gi;
/** A quoted string that names another host: `image-set("https://…")`, `src("//…")`. */
const REMOTE_STRING = /(["'])\s*(?:[a-z][a-z0-9+.-]*:)?[\\/]{2}[^"']*\1/gi;

function strip(css: string): string {
  return css
    .replace(IMPORT_RULE, "")
    .replace(URL_TOKEN, (token, double?: string, single?: string, bare?: string) => (isRemote((double ?? single ?? bare ?? "").trim()) ? 'url("")' : token))
    .replace(REMOTE_STRING, '""');
}

/**
 * `css` (a style sheet, a `style` attribute or a presentation attribute) without anything
 * that loads from another host: `@import` rules go, and remote `url()` targets and remote
 * URL strings become empty. Local references (`url(#arrow)`, `data:`) stay.
 */
export function stripRemoteCss(css: string): string {
  const stripped = strip(css);
  if (!stripped.includes("\\")) return stripped;
  // Escapes left: if they hide something remote, use the text with the escapes resolved.
  const plain = unescapeCss(stripped);
  const checked = strip(plain);
  return checked === plain ? stripped : checked;
}

/** Whether any candidate of a `srcset` is remote. */
export function srcsetIsRemote(srcset: string): boolean {
  return srcset
    .split(",")
    .map((candidate) => candidate.trim().split(/\s+/)[0])
    .some((url) => url !== "" && isRemote(url));
}

/** Attributes that make the browser fetch their value, on any element but a link. */
const FETCHING = ["src", "poster", "background", "href", "xlink:href", "data"];

/**
 * Adds the hooks to `purifier`: after its own cleaning, attributes that would fetch from
 * another host are removed, and CSS in attributes and `<style>` elements loses its remote
 * parts. Links (`<a href>`) are left: nothing is fetched until one is clicked, and clicks
 * go through `linkOpen.ts` to the system browser.
 */
export function refuseRemoteContent(purifier: DOMPurify): void {
  purifier.addHook("afterSanitizeAttributes", (node) => {
    if (!(node instanceof Element)) return;
    const link = node.localName === "a";
    for (const name of FETCHING) {
      if (link && (name === "href" || name === "xlink:href")) continue;
      const value = node.getAttribute(name);
      if (value !== null && isRemote(value)) node.removeAttribute(name);
    }
    const srcset = node.getAttribute("srcset");
    if (srcset !== null && srcsetIsRemote(srcset)) node.removeAttribute("srcset");
    for (const attribute of [...node.attributes]) {
      if (/url\(|@import|\\/i.test(attribute.value) && attribute.name !== "href") {
        const cleaned = stripRemoteCss(attribute.value);
        if (cleaned !== attribute.value) node.setAttribute(attribute.name, cleaned);
      }
    }
    if (node.localName === "style" && node.textContent) {
      const cleaned = stripRemoteCss(node.textContent);
      if (cleaned !== node.textContent) node.textContent = cleaned;
    }
  });
}
