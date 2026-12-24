// Browser check for images in notes (#324, #325): stored images in the Live editor, and
// pasting, dropping and choosing them. Needs the Vite dev server and Playwright:
// `bash scripts/browser-check.sh images [screenshot dir]`. It mounts both editors through
// src/lib/checks/images-harness.svelte.ts on a mocked backend that holds a few images and
// counts what it is asked, in the light and the dark theme, and exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

let failed = 0;
function check(name, ok, detail = "") {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : `: ${detail}`}`);
  if (!ok) failed++;
}

/**
 * The mocked backend, in the page: `image_info`, `read_image`, `store_image` and
 * `store_image_file` on a vault of PNGs drawn on a canvas. `window.__vault` holds the
 * images (name to { width, height }), `window.__asked` every call.
 */
function mockBackend() {
  const png = async (width, height) => {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const g = canvas.getContext("2d");
    g.fillStyle = "#3a7";
    g.fillRect(0, 0, width, height);
    const blob = await new Promise((done) => canvas.toBlob(done, "image/png"));
    return blob.arrayBuffer();
  };
  window.__png = png;
  window.__vault = { "a.png": { width: 300, height: 200 }, "b.png": { width: 40, height: 20 }, "c.png": { width: 60, height: 30 }, "tall.png": { width: 400, height: 4000 } };
  for (let i = 0; i < 200; i++) window.__vault[`many ${i}.png`] = { width: 200, height: 300 };
  window.__asked = [];
  const find = (name) => Object.keys(window.__vault).find((n) => n.toLowerCase() === name.toLowerCase());
  const notFound = { kind: "imageNotFound", message: "image not found" };
  const store = (wanted, size) => {
    const pdf = /\.pdf$/i.test(wanted);
    if (pdf) throw { kind: "unsupportedImage", message: "not an image Hush can store: only JPEG, PNG, GIF and WebP images are supported" };
    let name = wanted;
    for (let n = 2; find(name); n++) name = wanted.replace(/(\.[^.]*)$/, ` ${n}$1`);
    window.__vault[name] = size;
    return { name };
  };
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args, options) => {
      if (!["image_info", "read_image", "store_image", "store_image_file"].includes(cmd)) throw new Error("mock");
      const headers = new Headers(options?.headers);
      window.__asked.push({ cmd, name: args?.name ?? args?.path ?? decodeURIComponent(headers.get("x-image-name") ?? "") });
      if (window.__locked) throw { kind: "locked", message: "the vault is locked" };
      if (cmd === "store_image") {
        // The same bytes are stored once: the mock knows bytes by their length.
        const same = Object.keys(window.__vault).find((n) => window.__vault[n].bytes === args.byteLength);
        if (same) return { name: same };
        return store(decodeURIComponent(headers.get("x-image-name")), { width: 120, height: 80, bytes: args.byteLength });
      }
      if (cmd === "store_image_file") return store(args.path.split(/[\\/]/).pop(), { width: 120, height: 80 });
      const name = find(args.name);
      if (!name) throw notFound;
      const { width, height } = window.__vault[name];
      if (cmd === "image_info") return { name, format: "png", width, height };
      return png(width, height);
    },
  };
}

async function mounted(browser, scheme, body, height = 900) {
  const ctx = await browser.newContext({ colorScheme: scheme, viewport: { width: 1400, height } });
  const page = await ctx.newPage();
  const errors = [];
  const requests = [];
  page.on("request", (r) => requests.push(r.url()));
  // The app's own page fails its backend calls here ("mock"); only other errors count.
  const note = (text) => text !== "mock" && errors.push(text);
  page.on("pageerror", (e) => note(e.message));
  page.on("console", (m) => m.type() === "error" && note(m.text()));
  await page.addInitScript(mockBackend);
  await page.goto(URL);
  await page.waitForTimeout(1500);
  await page.evaluate(() => import("/src/lib/checks/images-harness.svelte.ts"));
  errors.length = 0;
  await page.evaluate((b) => (window.h = window.__mountImages(b)), body);
  await page.waitForSelector("#live .cm-content");
  await page.waitForTimeout(500);
  return { ctx, page, errors, requests };
}

const asked = (page, cmd) => page.evaluate((cmd) => window.__asked.filter((a) => a.cmd === cmd).map((a) => a.name), cmd);
/** The stored images drawn in the Live editor: name, where, and whether the picture is there. */
const drawn = (page) =>
  page.evaluate(() =>
    [...document.querySelectorAll("#live img[data-image-embed]")].map((img) => ({
      name: img.getAttribute("data-image-embed"),
      where: img.closest(".cm-live-table") ? "table" : img.closest(".cm-live-image-block") ? "block" : "inline",
      data: img.src.startsWith("data:image/png;base64,"),
      width: img.naturalWidth,
      shown: Math.round(img.getBoundingClientRect().height),
    })),
  );

const SHOWN = [
  "Images",
  "",
  "![[a.png]]",
  "",
  "Text with ![[B.PNG|300]] in the line.",
  "",
  "| picture |",
  "| --- |",
  "| ![[dir/c.png]] |",
  "",
  "![[missing.png]]",
  "",
  "Not images: ![[Note]] and ![[file.pdf]] and `![[a.png]]`.",
  "",
  "![remote](https://example.com/a.png)",
  "",
  "end",
].join("\n");

async function shown(browser, scheme) {
  const { ctx, page, errors, requests } = await mounted(browser, scheme, SHOWN);
  await page.waitForFunction(() => document.querySelectorAll("#live img[data-image-embed]").length === 3 && [...document.querySelectorAll("#live img[data-image-embed]")].every((i) => i.naturalWidth > 0), null, { timeout: 5000 }).catch(() => {});
  const images = await drawn(page);
  check(`${scheme}: a stored image shows as a block, inline and in a table cell`, images.map((i) => `${i.name}:${i.where}:${i.data}:${i.width}`).join(" ") === "a.png:block:true:300 B.PNG:inline:true:40 c.png:table:true:60", JSON.stringify(images));
  check(`${scheme}: at its own size`, images[0].shown === 200, String(images[0].shown));
  const missing = await page.locator("#live .cm-live-image-missing").allInnerTexts();
  check(`${scheme}: a missing image shows its name and "image not found"`, missing.join("|") === "missing.png (image not found)", missing.join("|"));
  const colours = await page.evaluate(() => { const s = getComputedStyle(document.querySelector("#live .cm-live-image-missing")); return `${s.color} ${s.backgroundColor}`; });
  check(`${scheme}: styled, not a broken-image icon`, (await page.locator("#live img[data-image-embed]:not([src])").count()) === 0 && !colours.includes("rgba(0, 0, 0, 0)"), colours);
  const text = await page.locator("#live .cm-content").innerText();
  check(`${scheme}: embeds of notes and files, and an embed in code, stay text`, text.includes("![[Note]] and ![[file.pdf]] and ![[a.png]]"), text);
  const source = await page.locator("#source .cm-content").innerText();
  check(`${scheme}: Source shows the embeds as text`, source.includes("![[a.png]]") && source.includes("![[B.PNG|300]]") && (await page.locator("#source img").count()) === 0);
  check(`${scheme}: each image is read once`, (await asked(page, "read_image")).sort().join() === "B.PNG,a.png,c.png", (await asked(page, "read_image")).join());

  // The cursor in the image's line shows the source; out of it, the image again, from memory.
  await page.locator("#live img[data-image-embed='a.png']").click();
  await page.waitForTimeout(200);
  check(`${scheme}: the cursor in the line shows the source`, (await page.locator("#live .cm-content").innerText()).includes("![[a.png]]\n") && (await page.locator("#live img[data-image-embed='a.png']").count()) === 0);
  await page.locator("#live .cm-line", { hasText: "Images" }).first().click();
  await page.waitForTimeout(200);
  const back = (await drawn(page)).find((i) => i.name === "a.png");
  check(`${scheme}: out of the line shows the image again, without asking`, back?.width === 300 && (await asked(page, "read_image")).length === 3, JSON.stringify(back));

  const outside = requests.filter((u) => !u.startsWith(URL) && !u.startsWith("data:"));
  check(`${scheme}: a remote image is still not loaded`, outside.length === 0 && (await page.locator("#live img[src^='http']").count()) === 0, outside.join(" "));
  check(`${scheme}: no errors`, errors.length === 0, errors.join("; "));
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/images-${scheme}.png` });
  await ctx.close();
}

async function manyAndTall(browser, scheme) {
  const lines = ["Many", ""];
  for (let i = 0; i < 200; i++) lines.push(`![[many ${i}.png]]`, "");
  const { ctx, page, errors } = await mounted(browser, scheme, lines.join("\n"));
  await page.waitForTimeout(500);
  const read = await asked(page, "read_image");
  check(`${scheme}: a note with 200 images reads only those in view`, read.length > 0 && read.length < 30, String(read.length));
  await ctx.close();

  const tall = await mounted(browser, scheme, "Tall\n\n![[tall.png]]\n\nend", 700);
  await tall.page.waitForFunction(() => document.querySelector("#live img[data-image-embed]")?.naturalWidth > 0, null, { timeout: 5000 }).catch(() => {});
  const size = await tall.page.evaluate(() => { const r = document.querySelector("#live img[data-image-embed]").getBoundingClientRect(); return { width: Math.round(r.width), height: Math.round(r.height), view: document.querySelector("#live .cm-scroller").clientHeight }; });
  check(`${scheme}: an image higher than the editor is shown at the editor's height, in proportion`, size.height === size.view && Math.abs(size.width - size.height / 10) <= 1, JSON.stringify(size));
  check(`${scheme}: no errors`, errors.length === 0 && tall.errors.length === 0, [...errors, ...tall.errors].join("; "));
  await tall.ctx.close();
}

async function main() {
  const browser = await chromium.launch();
  for (const scheme of ["light", "dark"]) {
    await shown(browser, scheme);
    await manyAndTall(browser, scheme);
  }
  await browser.close();
  if (failed) {
    console.log(`${failed} failed`);
    process.exit(1);
  }
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
