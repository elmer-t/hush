import { describe, expect, it } from "vitest";
import { dataUrl, NoteImages, type ImageInfo, type ImageSource } from "$lib/noteImages";
import { shownSize } from "$lib/liveBlocksView";

const info = (name: string, width: number | null = 30, height: number | null = 20): ImageInfo => ({ name, format: "png", width, height });

/** A vault with the images `stored` (name to byte length), counting what is asked. */
function vault(stored: Record<string, number>) {
  const asked = { info: [] as string[], bytes: [] as string[] };
  const find = (name: string) => Object.keys(stored).find((n) => n.toLowerCase() === name.toLowerCase());
  const source: ImageSource = {
    async info(name) {
      asked.info.push(name);
      const found = find(name);
      if (!found) throw { kind: "imageNotFound" };
      return info(found);
    },
    async bytes(name) {
      asked.bytes.push(name);
      return new ArrayBuffer(stored[find(name)!]);
    },
  };
  /** One character per byte, so the limit in a test is in bytes. */
  const toUrl = (bytes: ArrayBuffer) => "x".repeat(bytes.byteLength);
  return { asked, stored, images: (limit?: number) => new NoteImages(source, toUrl, limit) };
}

describe("the image cache (#324)", () => {
  it("asks for an image once, however often and under whatever case it is shown", async () => {
    const v = vault({ "a.png": 3 });
    const images = v.images();
    expect(images.known("a.png")).toBeUndefined();
    const [first, second] = await Promise.all([images.load("a.png"), images.load("A.PNG")]);
    expect(first).toEqual({ info: info("a.png"), url: "xxx" });
    expect(second).toBe(first);
    expect(images.known("A.png")).toBe(first);
    expect(await images.load("a.png")).toBe(first);
    expect(v.asked).toEqual({ info: ["a.png"], bytes: ["a.png"] });
  });

  it("tells the size before the bytes are there", async () => {
    const v = vault({ "a.png": 3 });
    const images = v.images();
    const heard: string[] = [];
    const loading = images.load("a.png", () => heard.push("info"));
    void loading.then(() => heard.push("image"));
    await loading;
    expect(heard).toEqual(["info", "image"]);
  });

  it("remembers that an image is missing until one is stored under the name", async () => {
    const v = vault({});
    const images = v.images();
    expect(await images.load("gone.png")).toBeNull();
    expect(images.known("GONE.png")).toBe("missing");
    expect(await images.load("gone.png")).toBeNull();
    expect(v.asked.info).toEqual(["gone.png"]);

    v.stored["Gone.png"] = 1;
    images.stored("Gone.png");
    expect(images.known("gone.png")).toBeUndefined();
    expect((await images.load("gone.png"))?.url).toBe("x");
  });

  it("does not call an image missing that was stored while the vault was asked", async () => {
    let answer!: () => void;
    const source: ImageSource = {
      info: () => new Promise((_, reject) => (answer = () => reject({ kind: "imageNotFound" }))),
      bytes: async () => new ArrayBuffer(1),
    };
    const images = new NoteImages(source);
    const asked = images.load("new.png");
    images.stored("new.png");
    answer();
    expect(await asked).toBeNull();
    expect(images.known("new.png")).toBeUndefined();
  });

  it("does not call an image missing when the vault could not be asked", async () => {
    const source: ImageSource = { info: async () => Promise.reject({ kind: "locked" }), bytes: async () => new ArrayBuffer(1) };
    const images = new NoteImages(source);
    expect(await images.load("a.png")).toBeNull();
    expect(images.known("a.png")).toBeUndefined();
  });

  it("makes a data: URL of the bytes, whatever their number", () => {
    expect(dataUrl(new Uint8Array([104, 105]).buffer, "png")).toBe("data:image/png;base64,aGk=");
    expect(dataUrl(new ArrayBuffer(0), "gif")).toBe("data:image/gif;base64,");
    // Longer than one piece, and not a multiple of three.
    const bytes = Uint8Array.from({ length: 70_001 }, (_, i) => (i * 7) % 256);
    const url = dataUrl(bytes.buffer, "jpeg");
    expect(url.startsWith("data:image/jpeg;base64,")).toBe(true);
    const back = Uint8Array.from(atob(url.slice(url.indexOf(",") + 1)), (c) => c.charCodeAt(0));
    expect(back).toEqual(bytes);
  });

  it("does not remember a failure to read the bytes", async () => {
    const v = vault({ "a.png": 1 });
    const source: ImageSource = { info: async (name) => info(name), bytes: async () => Promise.reject(new Error("locked")) };
    const images = new NoteImages(source);
    expect(await images.load("a.png")).toBeNull();
    expect(images.known("a.png")).toBeUndefined();
    expect(v.asked.bytes).toEqual([]);
  });

  it("drops the images used longest ago when the cache is full", async () => {
    const v = vault({ "a.png": 40, "b.png": 40, "c.png": 40 });
    const images = v.images(100);
    await images.load("a.png");
    await images.load("b.png");
    // `a` is used again, so `b` is the oldest when `c` needs the room.
    expect(images.known("a.png")).toBeTruthy();
    await images.load("c.png");
    expect(images.known("b.png")).toBeUndefined();
    expect(images.known("a.png")).toBeTruthy();
    expect(images.known("c.png")).toBeTruthy();
    // One image larger than the whole cache is still shown.
    const big = vault({ "big.png": 500 }).images(100);
    expect((await big.load("big.png"))?.url).toHaveLength(500);
    expect(big.known("big.png")).toBeTruthy();
  });

  it("remembers the height an image was drawn at", () => {
    const images = vault({}).images();
    expect(images.drawnHeight("a.png")).toBeUndefined();
    images.setDrawnHeight("A.png", 120);
    images.setDrawnHeight("a.png", 0);
    expect(images.drawnHeight("a.png")).toBe(120);
  });
});

describe("the size an image is drawn at (#324)", () => {
  it("is its own, or smaller when it is higher than the editor", () => {
    expect(shownSize(info("a.png", 300, 200), 600)).toEqual({ width: 300, height: 200 });
    expect(shownSize(info("a.png", 1000, 2000), 500)).toEqual({ width: 250, height: 500 });
    expect(shownSize(info("a.png", 1, 5000), 100)).toEqual({ width: 1, height: 100 });
    // An editor that has no height yet does not shrink anything.
    expect(shownSize(info("a.png", 300, 200), 0)).toEqual({ width: 300, height: 200 });
  });

  it("is unknown without a size from the backend", () => {
    expect(shownSize(info("a.png", null, null), 600)).toBeNull();
  });
});
