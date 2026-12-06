// Colours for code that cannot use `var(--token)`: the graph draws with WebGL and mermaid
// does colour maths of its own, and both need plain numbers. A token may hold any CSS colour
// (`oklch()`, `color-mix()`, a name, `#rgb`), so the browser works the value out (#254):
// a hidden element computes it, and when the result is not `rgb()` one canvas pixel is
// painted with it and read back.

export type Rgba = { r: number; g: number; b: number; a: number };

const HEX = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
const RGB = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/i;

/** `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()` and `rgba()` in numbers; `null` for anything else. */
export function parseColor(text: string): Rgba | null {
  const value = text.trim();
  const hex = HEX.exec(value)?.[1];
  if (hex) {
    const full = hex.length <= 4 ? [...hex].map((c) => c + c).join("") : hex;
    const part = (i: number) => parseInt(full.slice(i, i + 2), 16);
    return { r: part(0), g: part(2), b: part(4), a: full.length === 8 ? part(6) / 255 : 1 };
  }
  const rgb = RGB.exec(value);
  if (!rgb) return null;
  const alpha = rgb[4] === undefined ? 1 : rgb[4].endsWith("%") ? parseFloat(rgb[4]) / 100 : parseFloat(rgb[4]);
  return { r: Math.round(+rgb[1]), g: Math.round(+rgb[2]), b: Math.round(+rgb[3]), a: alpha };
}

/** `rgba(r, g, b, a)`, with the colour's own alpha multiplied by `alpha`. */
export function rgbaText(color: Rgba, alpha = 1): string {
  return `rgba(${color.r}, ${color.g}, ${color.b}, ${+(color.a * alpha).toFixed(3)})`;
}

/** `#rrggbb`; the alpha is dropped. */
export function hexText(color: Rgba): string {
  return "#" + [color.r, color.g, color.b].map((n) => n.toString(16).padStart(2, "0")).join("");
}

/** What the browser does for the resolver; replaced in unit tests, which have no DOM. */
export type ColorBackend = {
  /** The computed `color` of an element given `color: value`. An invalid value gives the inherited text colour. */
  compute(value: string): string;
  /** The pixel a canvas paints for the CSS colour `css`, or `null` when the canvas refuses it. */
  paint(css: string): Rgba | null;
};

const CACHE_SIZE = 200;

/**
 * A resolver on `backend`. It remembers what it has worked out until `forget` is called:
 * the same text can mean another colour after a theme change (`currentcolor`, or a value
 * that is no colour and so gives the text colour).
 */
export function colorResolver(backend: ColorBackend) {
  const cache = new Map<string, Rgba>();
  const resolve = (value: string): Rgba => {
    const hit = cache.get(value);
    if (hit) return hit;
    const computed = backend.compute(value);
    // Opaque black only when the browser can do neither; never seen with a real document.
    const color = parseColor(computed) ?? backend.paint(computed) ?? { r: 0, g: 0, b: 0, a: 1 };
    if (cache.size >= CACHE_SIZE) cache.clear();
    cache.set(value, color);
    return color;
  };
  return Object.assign(resolve, { forget: () => cache.clear() });
}

/** A fill no computed colour is written as (computed colours are never hex). */
const REFUSED = hexText({ r: 1, g: 2, b: 3, a: 1 });

let probe: HTMLElement | null = null;
let pixel: CanvasRenderingContext2D | null = null;

const browser: ColorBackend = {
  compute(value) {
    if (!probe?.isConnected) {
      probe = document.createElement("span");
      probe.hidden = true;
      document.documentElement.append(probe);
    }
    probe.style.color = "";
    probe.style.color = value;
    return getComputedStyle(probe).color;
  },
  paint(css) {
    pixel ??= Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
    if (!pixel) return null;
    pixel.clearRect(0, 0, 1, 1);
    // A canvas keeps its fill when it is given a value it can't read.
    const before = (pixel.fillStyle = REFUSED);
    pixel.fillStyle = css;
    if (pixel.fillStyle === before && parseColor(css) === null) return null;
    pixel.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = pixel.getImageData(0, 0, 1, 1).data;
    return { r, g, b, a: +(a / 255).toFixed(3) };
  },
};

const resolve = colorResolver(browser);

/**
 * Any CSS colour value in numbers, as the browser shows it. A value that is not a colour
 * gives the page's text colour, so a broken token never makes something invisible.
 */
export const resolveColor = (value: string): Rgba => resolve(value);

/** Drops what the resolver remembers. `theme.ts` calls it on every theme change, before its listeners. */
export const forgetColors = (): void => resolve.forget();

/** The text of the token `name` (`--accent`) on <html>, as it is now. */
export const tokenText = (name: string): string => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

/** The colour the token `name` holds now. */
export const tokenColor = (name: string): Rgba => resolveColor(tokenText(name));
