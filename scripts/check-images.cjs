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
        // The same bytes are stored once: the mock knows a pasted PNG by its width (in its header).
        const width = new DataView(args.buffer, args.byteOffset).getUint32(16);
        const same = Object.keys(window.__vault).find((n) => window.__vault[n].pasted === width);
        if (same) return { name: same };
        return store(decodeURIComponent(headers.get("x-image-name")), { width: 120, height: 80, pasted: width });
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

/** Pastes or drops `files` ({ name, type, bytes }) on the Live editor, with `text` beside them. */
const give = (page, kind, files, text = "", at = null) =>
  page.evaluate(
    async ([kind, files, text, at]) => {
      const data = new DataTransfer();
      for (const f of files) {
        // A real PNG for an image, `size` pixels wide: the width tells the mock which image it is.
        const bytes = f.type === "image/png" ? await window.__png(f.size, 10) : new ArrayBuffer(f.size);
        const file = new File([bytes], f.name, { type: f.type });
        if (f.huge) Object.defineProperty(file, "size", { value: 26 * 1024 * 1024 });
        data.items.add(file);
      }
      if (text) data.setData("text/plain", text);
      const content = document.querySelector("#live .cm-content");
      if (kind === "paste") return content.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
      const line = [...document.querySelectorAll("#live .cm-line")].find((l) => l.textContent.includes(at));
      const box = line.getBoundingClientRect();
      const where = { clientX: box.left + 2, clientY: box.top + box.height / 2, dataTransfer: data, bubbles: true, cancelable: true };
      line.dispatchEvent(new DragEvent("dragover", where));
      return line.dispatchEvent(new DragEvent("drop", where));
    },
    [kind, files, text, at],
  );

const png = (name, size) => ({ name, type: "image/png", size });
const doc = (page) => page.evaluate(() => window.h.doc());
const messages = (page) => page.evaluate(() => window.h.errors().filter(Boolean));
const settle = (page) => page.waitForTimeout(400);

async function inserted(browser, scheme) {
  const { ctx, page, errors } = await mounted(browser, scheme, "First line\n\nSecond line\n\nend");
  const mod = process.platform === "darwin" ? "Meta" : "Control";
  await page.locator("#live .cm-line", { hasText: "Second line" }).click();
  await page.keyboard.press("End");

  // A screenshot: the browser calls the clipboard's bitmap image.png.
  await give(page, "paste", [png("image.png", 11)]);
  await settle(page);
  let text = await doc(page);
  const pasted = /Second line!\[\[(Pasted image \d{14}\.png)\]\]/.exec(text)?.[1];
  check(`${scheme}: pasting a screenshot inserts one embed, named like Obsidian`, Boolean(pasted) && (text.match(/!\[\[/g) ?? []).length === 1, text);
  await page.locator("#live .cm-line", { hasText: "First line" }).click();
  await page.waitForFunction(() => document.querySelector("#live img[data-image-embed]")?.naturalWidth > 0, null, { timeout: 5000 }).catch(() => {});
  check(`${scheme}: and the image shows in Live`, (await drawn(page)).map((i) => `${i.name}:${i.data}`).join() === `${pasted}:true`, JSON.stringify(await drawn(page)));

  // The same image again: two embeds, one name.
  await page.keyboard.press("End");
  await give(page, "paste", [png("image.png", 11)]);
  await settle(page);
  text = await doc(page);
  check(`${scheme}: pasting the same image twice gives two embeds with the same name`, text.split(`![[${pasted}]]`).length === 3, text);

  // Undo and redo, in one step each.
  await page.keyboard.press(`${mod}+z`);
  await settle(page);
  check(`${scheme}: undo removes the embed`, (await doc(page)).split(`![[${pasted}]]`).length === 2, await doc(page));
  await page.keyboard.press(`${mod}+y`);
  await settle(page);
  check(`${scheme}: redo brings it back`, (await doc(page)).split(`![[${pasted}]]`).length === 3, await doc(page));

  // Text beside the image: the text is pasted, as before.
  const before = (await asked(page, "store_image")).length;
  await give(page, "paste", [png("image.png", 12)], "a cell");
  await settle(page);
  check(`${scheme}: a paste with text and an image pastes the text only`, (await doc(page)).includes("a cell") && (await asked(page, "store_image")).length === before, await doc(page));

  // A drop of three files, one of them a PDF, on the last line.
  await give(page, "drop", [png("one.png", 13), { name: "report.pdf", type: "application/pdf", size: 5 }, png("two.png", 14)], "", "end");
  await settle(page);
  text = await doc(page);
  check(`${scheme}: dropping three files, one a PDF, inserts the two images on lines of their own`, text.includes("![[one.png]]\n![[two.png]]\nend"), text);
  check(`${scheme}: and names the PDF in a message`, (await messages(page)).at(-1) === "Not inserted: report.pdf (not a JPEG, PNG, GIF or WebP image).", JSON.stringify(await messages(page)));
  await page.keyboard.press(`${mod}+z`);
  await settle(page);
  check(`${scheme}: one undo step for the whole drop`, !(await doc(page)).includes("one.png") && !(await doc(page)).includes("two.png"), await doc(page));

  // A different image under a taken name.
  await give(page, "drop", [png("a.png", 15)], "", "end");
  await settle(page);
  check(`${scheme}: a different image with a taken name is inserted with a number`, (await doc(page)).includes("![[a 2.png]]end"), await doc(page));

  // Over the cap: refused without being read or sent.
  const sent = (await asked(page, "store_image")).length;
  const length = (await doc(page)).length;
  await give(page, "drop", [{ ...png("huge.png", 16), huge: true }], "", "end");
  await settle(page);
  check(`${scheme}: an image over the cap gives a message and inserts nothing`, (await messages(page)).at(-1) === "Not inserted: huge.png (larger than 25 MB)." && (await doc(page)).length === length && (await asked(page, "store_image")).length === sent, JSON.stringify(await messages(page)));

  // "Insert image…": the paths the file dialog gave, in one undo step.
  await page.locator("#live .cm-line", { hasText: "First line" }).click();
  await page.keyboard.press("End");
  await page.evaluate(() => window.h.live.insertImageFiles(["C:\\Pictures\\boat.png", "/home/me/harbour.png"]));
  await settle(page);
  check(`${scheme}: chosen files are inserted by their file names`, (await doc(page)).includes("\n![[boat.png]]\n![[harbour.png]]\n"), await doc(page));
  await page.keyboard.press(`${mod}+z`);
  await settle(page);
  check(`${scheme}: in one undo step`, !(await doc(page)).includes("boat.png") && !(await doc(page)).includes("harbour.png"), await doc(page));

  // Typing while the image is stored: the embed goes where the paste started.
  await page.evaluate(() => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (cmd, ...rest) => {
      if (cmd === "store_image") await new Promise((done) => setTimeout(done, 600));
      return invoke(cmd, ...rest);
    };
  });
  await give(page, "paste", [png("slow.png", 17)]);
  await page.keyboard.type(" typed");
  await page.waitForTimeout(1000);
  check(`${scheme}: text typed while an image is stored stays after the embed`, (await doc(page)).includes("![[slow.png]] typed\n"), await doc(page));

  // A locked vault stores nothing.
  await page.evaluate(() => (window.__locked = true));
  const locked = (await doc(page)).length;
  await give(page, "paste", [png("image.png", 18)]);
  await page.waitForTimeout(1000);
  check(`${scheme}: with the vault locked nothing is inserted, and the message says so`, (await doc(page)).length === locked && /locked/.test((await messages(page)).at(-1) ?? ""), JSON.stringify(await messages(page)));

  check(`${scheme}: Source shows no images`, (await page.locator("#source img").count()) === 0);
  check(`${scheme}: no errors`, errors.length === 0, errors.join("; "));
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/images-inserted-${scheme}.png` });
  await ctx.close();
}

/** An embed that found no image shows the picture once an image is stored under its name. */
async function foundLater(browser, scheme) {
  const { ctx, page, errors } = await mounted(browser, scheme, "Top\n\n![[later.png]]\n\nend");
  check(`${scheme}: not found at first`, (await page.locator("#live .cm-live-image-missing").count()) === 1);
  await give(page, "drop", [png("later.png", 21)], "", "end");
  await page.waitForFunction(() => [...document.querySelectorAll("#live img[data-image-embed]")].filter((i) => i.naturalWidth > 0).length === 2, null, { timeout: 5000 }).catch(() => {});
  const images = await drawn(page);
  check(`${scheme}: storing an image under that name shows it in the embed that was there`, images.length === 2 && images.every((i) => i.name === "later.png" && i.data) && (await page.locator("#live .cm-live-image-missing").count()) === 0, JSON.stringify(images));
  check(`${scheme}: no errors`, errors.length === 0, errors.join("; "));
  await ctx.close();
}

async function main() {
  const browser = await chromium.launch();
  for (const scheme of ["light", "dark"]) {
    await shown(browser, scheme);
    await manyAndTall(browser, scheme);
    await inserted(browser, scheme);
    await foundLater(browser, scheme);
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
