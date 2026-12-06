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

/** CSS escapes resolved (`\75 rl` is `url`), so a remote URL cannot hide behind them. */
function unescapeCss(css: string): string {
  return css.replace(/\\([0-9a-f]{1,6})[ \t\n\r\f]?|\\([^\n\r\f0-9a-f])/gi, (_, hex: string | undefined, char: string | undefined) => {
    if (char !== undefined) return char;
    const code = parseInt(hex!, 16);
    return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : "�";
  });
}

const SPACE = /[ \t\n\r\f]/;
/** A character of a CSS name; a backslash starts an escape, which is part of the name too. */
const NAME = /[-\w\\@\u0080-￿]/;

/**
 * `css` (a style sheet, a `style` attribute or a presentation attribute) without anything
 * that loads from another host: `@import` rules go, and remote `url()` targets and remote
 * URL strings inside a function (`image-set("…")`, `src("…")`) become empty. Local
 * references (`url(#arrow)`, `data:`) stay, and so does every other character: text that
 * is kept is kept as written, escapes included.
 *
 * Read token by token the way a browser reads CSS (comments, strings, names with escapes,
 * `url(` with or without quotes), because a pattern over the whole text can be led astray:
 * in `content:"url(";background:url(https://…)` the first `url(` is only text in a string.
 */
export function stripRemoteCss(css: string): string {
  let out = "";
  let at = 0;
  /** How many functions are open: a string in one may be a URL the function loads. */
  let depth = 0;

  /** The end of the string that opens at `from`: after its closing quote, or where its line ends. */
  const stringEnd = (from: number): number => {
    const quote = css[from];
    let i = from + 1;
    while (i < css.length && css[i] !== quote && !/[\n\r\f]/.test(css[i])) i += css[i] === "\\" ? 2 : 1;
    return Math.min(css[i] === quote ? i + 1 : i, css.length);
  };
  /** What the string from `from` to `end` says. */
  const stringValue = (from: number, end: number): string => {
    const closed = end - from >= 2 && css[end - 1] === css[from] && css[end - 2] !== "\\";
    return unescapeCss(css.slice(from + 1, closed ? end - 1 : end));
  };
  const skipSpace = (from: number): number => {
    let i = from;
    while (i < css.length && SPACE.test(css[i])) i++;
    return i;
  };

  while (at < css.length) {
    const char = css[at];
    if (char === "/" && css[at + 1] === "*") {
      const close = css.indexOf("*/", at + 2);
      const end = close < 0 ? css.length : close + 2;
      out += css.slice(at, end);
      at = end;
    } else if (char === '"' || char === "'") {
      const end = stringEnd(at);
      out += depth > 0 && isRemote(stringValue(at, end)) ? '""' : css.slice(at, end);
      at = end;
    } else if (NAME.test(char)) {
      let end = at;
      while (end < css.length && NAME.test(css[end])) {
        // An escape takes the next character with it; a hex escape also one space after it.
        if (css[end] === "\\") {
          const hex = /^[0-9a-f]{1,6}[ \t\n\r\f]?/i.exec(css.slice(end + 1, end + 8));
          end += hex ? hex[0].length : 1;
        }
        end++;
      }
      end = Math.min(end, css.length);
      const name = unescapeCss(css.slice(at, end)).toLowerCase();
      if (name === "@import") {
        // The whole rule goes, up to its `;` (one inside a string or `url()` does not end it).
        let i = end;
        while (i < css.length && css[i] !== ";") {
          if (css[i] === '"' || css[i] === "'") i = stringEnd(i);
          else if (css[i] === "(") i = bareEnd(css, i + 1);
          else i++;
        }
        at = Math.min(i + 1, css.length);
      } else if (name === "url" && css[end] === "(") {
        const start = skipSpace(end + 1);
        if (css[start] === '"' || css[start] === "'") {
          const stop = stringEnd(start);
          const close = skipSpace(stop);
          const closed = css[close] === ")";
          if (isRemote(stringValue(start, stop).trim())) {
            out += closed || close >= css.length ? 'url("")' : 'url(""';
            at = closed ? close + 1 : stop;
            if (!closed && close < css.length) depth++;
          } else {
            out += css.slice(at, stop);
            at = stop;
            depth++;
          }
        } else {
          const stop = bareEnd(css, start);
          const closed = css[stop - 1] === ")" && stop > start;
          const value = unescapeCss(css.slice(start, closed ? stop - 1 : stop)).trim();
          out += isRemote(value) ? 'url("")' : css.slice(at, stop);
          at = stop;
        }
      } else {
        out += css.slice(at, end);
        at = end;
      }
    } else {
      if (char === "(") depth++;
      else if (char === ")") depth = Math.max(0, depth - 1);
      out += char;
      at++;
    }
  }
  return out;
}

/** After the `)` that closes what opened before `from`, or the end of the text; escapes are skipped. */
function bareEnd(css: string, from: number): number {
  let i = from;
  while (i < css.length && css[i] !== ")") i += css[i] === "\\" ? 2 : 1;
  return Math.min(i + 1, css.length);
}

/** Whether any candidate of a `srcset` is remote. */
export function srcsetIsRemote(srcset: string): boolean {
  return srcset
    .split(",")
    .map((candidate) => candidate.trim().split(/\s+/)[0])
    .some((url) => url !== "" && isRemote(url));
}

/** Where a link points: fetched on any element but `<a>`, where it waits for a click. */
const LINK_TARGETS = ["href", "xlink:href"];
/** Attributes that make the browser fetch their value. */
const FETCHING = ["src", "poster", "background", "data", ...LINK_TARGETS];
/** Attributes whose value is a URL, a name or text for the reader: never read as CSS. */
const NOT_CSS = new Set([...FETCHING, "srcset", "alt", "title", "id", "class", "d", "points"]);

/**
 * Whether the value of attribute `name` may be CSS: `style`, and the presentation
 * attributes of SVG (`fill`, `filter`, `mask`, `cursor` and the rest). Every attribute is
 * taken for one unless it is known not to be, so a new presentation attribute is covered.
 */
export function holdsCss(name: string): boolean {
  const lower = name.toLowerCase();
  return !NOT_CSS.has(lower) && !lower.startsWith("aria-") && !lower.startsWith("data-");
}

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
      if (link && LINK_TARGETS.includes(name)) continue;
      const value = node.getAttribute(name);
      if (value !== null && isRemote(value)) node.removeAttribute(name);
    }
    const srcset = node.getAttribute("srcset");
    if (srcset !== null && srcsetIsRemote(srcset)) node.removeAttribute("srcset");
    for (const attribute of [...node.attributes]) {
      if (!holdsCss(attribute.name)) continue;
      const cleaned = stripRemoteCss(attribute.value);
      if (cleaned !== attribute.value) node.setAttribute(attribute.name, cleaned);
    }
    if (node.localName === "style" && node.textContent) {
      const cleaned = stripRemoteCss(node.textContent);
      if (cleaned !== node.textContent) node.textContent = cleaned;
    }
  });
}
