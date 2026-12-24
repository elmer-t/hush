import { nameKey } from "$lib/imageEmbed";

/**
 * The images of the open vault as the editor shows them (#324): each is asked from the
 * backend once and kept in memory as a `data:` URL, so a widget that is drawn again (the
 * cursor left its line, the user scrolled back) shows it at once.
 *
 * A `data:` URL and not a `blob:` URL or a custom URL scheme: the Content-Security-Policy
 * already allows it, and it has no path to disk. Nothing here is stored; locking reloads
 * the page, which clears it.
 */

export type ImageFormat = "jpeg" | "png" | "gif" | "webp";

/** An image without its bytes, as `image_info` answers. */
export type ImageInfo = {
  name: string;
  format: ImageFormat;
  /** In pixels as shown; null when the backend could not read the header. */
  width: number | null;
  height: number | null;
};

/** Where the images come from: the backend in the app, a mock in tests and checks. */
export type ImageSource = {
  /** Rejects when no image has the name, or the vault is locked. */
  info(name: string): Promise<ImageInfo>;
  bytes(name: string): Promise<ArrayBuffer>;
};

/** A loaded image: what an `<img>` needs. */
export type LoadedImage = { info: ImageInfo; url: string };

/** What is known of a name right now, without asking. */
export type Known = LoadedImage | "missing" | undefined;

/** About 100 MB of `data:` URLs (a JavaScript string takes two bytes a character). */
export const CACHE_LIMIT_CHARS = 50_000_000;

/** `bytes` as a `data:` URL of `format`, through an in-memory Blob. */
async function dataUrl(bytes: ArrayBuffer, format: ImageFormat): Promise<string> {
  const reader = new FileReader();
  const done = new Promise<string>((resolve, reject) => {
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
  });
  reader.readAsDataURL(new Blob([bytes], { type: `image/${format}` }));
  return done;
}

export class NoteImages {
  // In order of last use: a Map keeps insertion order, and a used entry is put back last.
  private loaded = new Map<string, LoadedImage>();
  private missing = new Set<string>();
  private pending = new Map<string, Promise<LoadedImage | null>>();
  private chars = 0;
  /** The height each image was last drawn at, so one not drawn yet gets a good guess. */
  private heights = new Map<string, number>();

  constructor(
    private source: ImageSource,
    private toUrl: (bytes: ArrayBuffer, format: ImageFormat) => Promise<string> = dataUrl,
    private limit = CACHE_LIMIT_CHARS,
  ) {}

  /** What the cache holds for `name`; a loaded image counts as used. */
  known(name: string): Known {
    const key = nameKey(name);
    const image = this.loaded.get(key);
    if (image) {
      this.loaded.delete(key);
      this.loaded.set(key, image);
      return image;
    }
    return this.missing.has(key) ? "missing" : undefined;
  }

  /**
   * The image named `name`, or null when there is none (or the vault is locked). Asked
   * from the backend once, however many widgets want it at the same time. `onInfo` hears
   * the size as soon as it is known, before the bytes, so room can be made.
   */
  load(name: string, onInfo?: (info: ImageInfo) => void): Promise<LoadedImage | null> {
    const key = nameKey(name);
    const known = this.known(name);
    if (known) return Promise.resolve(known === "missing" ? null : known);
    let request = this.pending.get(key);
    if (!request) {
      request = this.fetch(key, name).finally(() => this.pending.delete(key));
      this.pending.set(key, request);
    }
    if (onInfo) void this.infos.get(key)?.then((info) => info && onInfo(info));
    return request;
  }

  private infos = new Map<string, Promise<ImageInfo | null>>();

  private async fetch(key: string, name: string): Promise<LoadedImage | null> {
    const info = this.source.info(name).catch(() => null);
    this.infos.set(key, info);
    try {
      const found = await info;
      if (!found) {
        this.missing.add(key);
        return null;
      }
      const url = await this.toUrl(await this.source.bytes(name), found.format);
      const image = { info: found, url };
      this.keep(key, image);
      return image;
    } catch {
      // Removed or locked between the two calls: not shown, and asked again next time.
      return null;
    } finally {
      this.infos.delete(key);
    }
  }

  private keep(key: string, image: LoadedImage) {
    this.loaded.set(key, image);
    this.chars += image.url.length;
    for (const [oldest, old] of this.loaded) {
      if (this.chars <= this.limit || oldest === key) break;
      this.loaded.delete(oldest);
      this.chars -= old.url.length;
    }
  }

  /** An image was stored under `name`: an embed that found none must ask again. */
  stored(name: string) {
    this.missing.delete(nameKey(name));
  }

  drawnHeight(name: string): number | undefined {
    return this.heights.get(nameKey(name));
  }

  setDrawnHeight(name: string, height: number) {
    if (height > 0) this.heights.set(nameKey(name), height);
  }
}
