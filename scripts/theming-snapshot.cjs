// Before/after comparison for styling changes (#254): takes a screenshot and the computed
// style of every element on the Unlock screen, the workspace (Source and Live), the graph,
// Settings and the Activity panel, in light and dark, and compares two such runs.
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   NODE_PATH=$(npm root -g) node scripts/theming-snapshot.cjs take <dir>
//   NODE_PATH=$(npm root -g) node scripts/theming-snapshot.cjs diff <dir of main> <dir of branch> [--all]
// `diff` prints each computed property that differs, grouped by value pair, and exits 1 if any.
const fs = require("node:fs");
const path = require("node:path");

const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const NOTE = [
  "---", "tags: [alpha]", "---", "# Heading one", "", "Body text with **bold**, *italic*, `code`, ==mark== and a [[Beta]] link.", "",
  "## Heading two", "", "- item one", "- [ ] task", "", "> [!note] A callout", "> text", "", "| a | b |", "|---|---|", "| 1 | 2 |", "",
  "```js", "const answer = 42; // comment", "```", "", "```mermaid", "flowchart TD", "  A[Start] --> B[Done]", "```", "",
].join("\n");

/** Runs in the page before the app. `snap.locked` in sessionStorage shows the Unlock screen. */
function backend(note) {
  const locked = () => sessionStorage.getItem("snap.locked") === "1";
  const titles = { 1: "Alpha", 2: "Beta" };
  const bodies = { 1: note, 2: "Beta body" };
  const summary = (id) => ({ id, folder: "docs", title: titles[id], author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.6e12, updatedAt: 1.7e12 });
  const meta = { author: null, topic: null, rating: null, tags: ["alpha"], frontmatterTags: ["alpha"], attributes: [] };
  const graph = {
    nodes: [
      { key: "n1", kind: "note", id: 1, label: "Alpha", folder: "docs", topic: null, tags: ["alpha"], depth: 0 },
      { key: "n2", kind: "note", id: 2, label: "Beta", folder: "docs", topic: null, tags: [], depth: 1 },
      { key: "t1", kind: "tag", id: null, label: "alpha", folder: "", topic: null, tags: [], depth: 1 },
    ],
    edges: [{ source: "n1", target: "n2", kind: "link", score: null }, { source: "n1", target: "t1", kind: "tag", score: null }],
    total: 3, capped: false, meaningUnavailable: false,
  };
  const model = { model: "m", readyModel: "m", load: { state: "ready" }, reduced: null };
  const commands = {
    vault_status: () => (locked() ? null : { name: "work", path: "C:\\vaults\\work.hush", icon: null }),
    recent_vaults: () => [{ path: "C:\\vaults\\work.hush", name: "work", exists: true }], folders: () => ["docs"], folder_sizes: () => [{ path: "docs", bytes: 1000 }],
    folder_notes: ({ folder }) => (folder === "docs" ? [1, 2].map((id) => ({ ...summary(id), size: 1000 })) : []),
    sidebar_view: () => "tree", sidebar_folder: () => null, sidebar_search_scope: () => "folder", sidebar_search_mode: () => "words",
    confirm_trash: () => true, graph_scope: () => null, graph: () => graph, recent_opened_collapsed: () => false, auto_lock_minutes: () => 10,
    trash_count: () => 0, trash_entries: () => [], collapsed_sections: () => [], tag_suggestions: () => [], related_notes: () => [], backlinks: () => [], outgoing_links: () => [],
    index_status: () => ({ state: "idle" }), model_status: () => model,
    model_overview: () => ({ status: model, model: "m", notes: 2, defaultRate: 1, models: [] }),
    search_facets: () => ({ tags: [], authors: [], topics: [], attributes: [] }),
    last_opened_note: () => null, recent_opened_notes: () => [summary(1)], recent_opened_count: () => 10,
    open_note: ({ id }) => ({ note: { ...summary(id), body: bodies[id], tags: [] }, meta, position: null }),
    save_note: ({ id }) => ({ summary: summary(id), meta }),
    restore_position: () => true, vault_icon: () => null, import_rules: () => [], import_target_notes: () => 0,
    default_author: () => "", trash_days: () => 30, index_all_cores: () => false, memory_security: () => ({ on: false, active: false }),
    gpu_status: () => ({ adapters: [], best: null, enabled: true, model: "m", device: "cpu", reason: null, gpuModel: "m" }),
    tag_list: () => [], tag_training: () => [], model_downloads: () => [], suggestion_threshold: () => ({ model: "m", threshold: null, default: 0.8 }),
    vault_space: () => ({ fileBytes: 1e6, reclaimableBytes: 0, trashNotes: 0, trashTextBytes: 0, neededBytes: 1e6, incremental: true, worthCompacting: false }),
    search_notes: () => ({ hits: [], newestFirst: false, cancelled: false }), os_locale: () => "en-US",
    third_party_notices: () => "", activity: () => [], activity_log: () => [],
  };
  localStorage.setItem("hush.graph.display", JSON.stringify({ labelSize: 0 }));
  window.__unmocked = [];
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args) => {
      if (cmd.startsWith("plugin:")) return cmd === "plugin:app|version" ? "0.4.0" : 0;
      if (!(cmd in commands)) return window.__unmocked.push(cmd), null;
      return commands[cmd](args ?? {});
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

/** Every element's computed style, keyed by its place in the document. Svelte's and CodeMirror's generated class names are left out. */
function styles() {
  const out = {};
  const name = (el) => {
    const classes = [...el.classList].filter((c) => !/^svelte-|^ͼ|^s-/.test(c)).join(".");
    const index = el.parentElement ? [...el.parentElement.children].indexOf(el) : 0;
    return `${el.tagName.toLowerCase()}${classes ? "." + classes : ""}[${index}]`;
  };
  for (const el of document.querySelectorAll("body *")) {
    // Inside an SVG the drawing is compared by screenshot; the cursor blinks.
    if ((el.closest("svg") && el.tagName.toLowerCase() !== "svg") || el.closest(".cm-cursorLayer")) continue;
    const parts = [];
    for (let e = el; e && e !== document.body; e = e.parentElement) parts.unshift(name(e));
    const computed = getComputedStyle(el);
    const props = {};
    for (const p of computed) if (!p.startsWith("--")) props[p] = computed.getPropertyValue(p);
    for (const pseudo of ["::before", "::after", "::placeholder"]) {
      const c = getComputedStyle(el, pseudo);
      if (pseudo !== "::placeholder" && (c.content === "none" || c.content === "normal")) continue;
      for (const p of ["color", "background-color", "font-size", "border-radius", "content", "opacity"]) props[`${pseudo} ${p}`] = c.getPropertyValue(p);
    }
    out[parts.join(" > ")] = props;
  }
  return out;
}

async function take(dir) {
  const { chromium } = require("playwright");
  fs.mkdirSync(dir, { recursive: true });
  const browser = await chromium.launch();
  for (const scheme of ["light", "dark"]) {
    const ctx = await browser.newContext({ colorScheme: scheme, viewport: { width: 1400, height: 900 } });
    const page = await ctx.newPage();
    page.on("pageerror", (e) => console.log(`page error (${scheme}): ${e.message}`));
    await page.addInitScript(backend, NOTE);
    const save = async (scene) => {
      await page.waitForTimeout(700);
      await page.screenshot({ path: path.join(dir, `${scene}-${scheme}.png`) });
      fs.writeFileSync(path.join(dir, `${scene}-${scheme}.json`), JSON.stringify(await page.evaluate(styles)));
      console.log(`took ${scene}-${scheme}`);
    };
    const open = async (mode) => {
      await page.addInitScript((m) => localStorage.setItem("hush.layout.editorMode", JSON.stringify(m)), mode);
      await page.goto(URL);
      await page.locator(".row.folder[title=docs]").waitFor();
      if (!(await page.locator(".row.note").count())) await page.locator(".row.folder[title=docs]").click();
      await page.locator(".row.note", { hasText: "Alpha" }).first().click();
      await page.locator("main .cm-content").waitFor();
    };

    await page.goto(URL);
    await page.evaluate(() => sessionStorage.setItem("snap.locked", "1"));
    await page.reload();
    await page.getByText("Unlock a vault").waitFor();
    await save("unlock");
    await page.evaluate(() => sessionStorage.setItem("snap.locked", "0"));

    await open("source");
    await save("source");
    await page.locator("main .cm-content").click();
    await page.keyboard.press("Control+a");
    await save("source-selected");
    await page.keyboard.press("Control+f");
    await save("source-find");
    await page.keyboard.press("Escape");

    await open("live");
    await page.waitForFunction(() => document.querySelector('.mermaid-block[data-state="done"]'), null, { timeout: 30000 }).catch(() => console.log("diagram not rendered"));
    await save("live");

    await page.keyboard.press("Control+j");
    await save("activity");
    await page.keyboard.press("Control+j");

    await page.locator("header button", { hasText: "Graph" }).click();
    await page.locator("canvas.sigma-labels").waitFor();
    await page.waitForTimeout(2500);
    await save("graph");

    await page.locator('header button[aria-label="Settings"]').click();
    await page.locator("#settings-general").waitFor();
    await save("settings");
    await page.evaluate(() => document.querySelector("main .page:not([hidden])")?.scrollTo(0, 1e6));
    await page.locator("header button", { hasText: "Import" }).click();
    await save("import");
    const unmocked = await page.evaluate(() => [...new Set(window.__unmocked)]);
    if (unmocked.length) console.log(`commands answered with null: ${unmocked.join(", ")}`);
    await ctx.close();
  }
  await browser.close();
}

// Sizes and positions follow from the other properties; `--all` lists them too.
const DERIVED = /^(inline-size|block-size|width|height|perspective-origin|transform-origin|top|left|right|bottom|inset-.*)$/;

function diff(a, b, all) {
  let total = 0;
  for (const file of fs.readdirSync(a).filter((f) => f.endsWith(".json")).sort()) {
    const before = JSON.parse(fs.readFileSync(path.join(a, file), "utf8"));
    if (!fs.existsSync(path.join(b, file))) { console.log(`${file}: missing in ${b}`); total++; continue; }
    const after = JSON.parse(fs.readFileSync(path.join(b, file), "utf8"));
    const groups = new Map();
    const note = (key, where) => groups.set(key, [...(groups.get(key) ?? []), where]);
    for (const el of Object.keys(before)) {
      if (!(el in after)) { note("element gone", el); continue; }
      for (const p of Object.keys(before[el])) if (before[el][p] !== after[el][p] && (all || !DERIVED.test(p))) note(`${p}: ${before[el][p]} -> ${after[el][p]}`, el);
    }
    for (const el of Object.keys(after)) if (!(el in before)) note("element added", el);
    if (!groups.size) { console.log(`${file}: same`); continue; }
    console.log(`${file}: ${groups.size} kind(s) of difference`);
    for (const [key, where] of groups) {
      total++;
      console.log(`  ${key}  (${where.length}×, e.g. ${where[0].split(" > ").slice(-2).join(" > ")})`);
    }
  }
  if (total) process.exit(1);
  console.log("\nNo computed style differs.");
}

const [mode, a, b] = process.argv.slice(2);
if (mode === "take" && a) take(a).catch((e) => { console.error(e); process.exit(1); });
else if (mode === "diff" && a && b) diff(a, b, process.argv.includes("--all"));
else { console.error("usage: theming-snapshot.cjs take <dir> | diff <dir> <dir>"); process.exit(2); }
