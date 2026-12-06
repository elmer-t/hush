// Browser check for note content (#255): it loads nothing from another host even where no
// policy stops it. Also checks that the safe mode switch and its top-bar marker are gone (#264).
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   bash scripts/browser-check.sh remote-content [screenshot dir]
// Exits 1 when a check fails.
//
// The dev server sends no Content-Security-Policy, so the page here is as unprotected as
// one can be: a request that note content makes is seen. What this cannot check is the
// policy itself; that is sent by the app for its own pages only
// and needs a built app (verify-hush on Windows).
const { chromium } = require("playwright");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];
const REMOTE = "https://tracker.example";
const NOTE = [
  "A remote image: ![pixel](" + REMOTE + "/markdown.png) and a local one: ![dot](data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==)",
  "",
  "![protocol-relative](//tracker.example/relative.png)",
  "",
  "| a | b |",
  "|---|---|",
  "| ![in a table](" + REMOTE + "/table.png) | 2 |",
  "",
  "```mermaid",
  "flowchart TD",
  '  A["<img src=\'' + REMOTE + "/label.png'> label\"] --> B[Done]",
  "```",
  "",
  // Mermaid's grammar takes no parenthesis in a style, so this one is a diagram error; were
  // that to change, the sanitizer removes the URL (remoteContent.test.ts). No request either way.
  "```mermaid",
  "flowchart TD",
  "  C[Styled] --> D[Done]",
  "  classDef leak fill:#fff,background:url(" + REMOTE + "/classdef.png)",
  "  class C leak",
  "```",
  "",
].join("\n");

/** Runs in the page before the app. */
function backend(note) {
  const bodies = { 1: note, 2: "Beta body" };
  const summary = (id) => ({ id, folder: "docs", title: id === 1 ? "Alpha" : "Beta", author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.6e12, updatedAt: 1.7e12 });
  const meta = { author: null, topic: null, rating: null, tags: [], frontmatterTags: [], attributes: [] };
  const model = { model: "m", readyModel: "m", load: { state: "ready" }, reduced: null };
  const state = (key, initial) => JSON.parse(sessionStorage.getItem(key) ?? JSON.stringify(initial));
  const keep = (key, value) => sessionStorage.setItem(key, JSON.stringify(value));
  const log = (entry) => keep("check.log", [...state("check.log", []), entry]);
  const commands = {
    vault_status: () => ({ name: "work", path: "C:\\vaults\\work.hush", icon: null }),
    recent_vaults: () => [], folders: () => ["docs"], folder_sizes: () => [{ path: "docs", bytes: 1000 }],
    folder_notes: ({ folder }) => (folder === "docs" ? [1, 2].map((id) => ({ ...summary(id), size: 1000 })) : []),
    sidebar_view: () => "tree", sidebar_folder: () => null, sidebar_search_scope: () => "folder", sidebar_search_mode: () => "words",
    confirm_trash: () => true, graph_scope: () => null, recent_opened_collapsed: () => false, auto_lock_minutes: () => 10,
    trash_count: () => 0, trash_entries: () => [], collapsed_sections: () => [], tag_suggestions: () => [], related_notes: () => [], backlinks: () => [], outgoing_links: () => [],
    index_status: () => ({ state: "idle" }), model_status: () => model, model_overview: () => ({ status: model, model: "m", notes: 2, defaultRate: 1, models: [] }),
    search_facets: () => ({ tags: [], authors: [], topics: [], attributes: [] }), search_notes: () => ({ hits: [], newestFirst: false, cancelled: false }),
    last_opened_note: () => null, recent_opened_notes: () => [], recent_opened_count: () => 10,
    open_note: ({ id }) => ({ note: { ...summary(id), body: state("check.body." + id, bodies[id]), tags: [] }, meta, position: null }),
    save_note: ({ id, body }) => { keep("check.body." + id, body); log(`save ${id}`); return { summary: summary(id), meta }; },
    restore_position: () => true, vault_icon: () => null, default_author: () => "", trash_days: () => 30, index_all_cores: () => false,
    memory_security: () => ({ on: false, active: false }), os_locale: () => "en-US",
    gpu_status: () => ({ adapters: [], best: null, enabled: true, model: "m", device: "cpu", reason: null, gpuModel: "m" }),
    tag_list: () => [], tag_training: () => [], model_downloads: () => [], suggestion_threshold: () => ({ model: "m", threshold: null, default: 0.8 }),
    vault_space: () => ({ fileBytes: 1e6, reclaimableBytes: 0, trashNotes: 0, trashTextBytes: 0, neededBytes: 1e6, incremental: true, worthCompacting: false }),
    third_party_notices: () => "",
    theme_state: () => ({ safeMode: false, themes: [], chosen: null, folder: "C:\\Users\\me\\AppData\\Roaming\\hush\\themes" }),
  };
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args) => {
      if (cmd.startsWith("plugin:")) return cmd === "plugin:app|version" ? "0.4.0" : 0;
      return cmd in commands ? commands[cmd](args ?? {}) : null;
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok, detail = "") => {
    console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : `: ${detail}`}`);
    if (!ok) fails.push(name);
  };
  const errors = [];

  async function open(scheme, width, mode) {
    const ctx = await browser.newContext({ colorScheme: scheme, viewport: { width, height: 700 } });
    const page = await ctx.newPage();
    page.on("pageerror", (e) => errors.push(e.message));
    // Every request that leaves the dev server is recorded, and answered with nothing.
    const remote = [];
    await ctx.route((url) => !url.href.startsWith(URL) && !/^(data|blob|about):/.test(url.protocol), (route) => {
      remote.push(route.request().url());
      return route.abort();
    });
    await page.addInitScript(backend, NOTE);
    await page.addInitScript((m) => localStorage.setItem("hush.layout.editorMode", JSON.stringify(m)), mode);
    await page.goto(URL);
    await page.locator(".row.folder[title=docs]").waitFor();
    if (!(await page.locator(".row.note").count())) await page.locator(".row.folder[title=docs]").click();
    return { ctx, page, remote };
  }
  const openNote = async (page, title) => {
    if (!(await page.locator(".row.note").count())) await page.locator(".row.folder[title=docs]").click();
    await page.locator(".row.note", { hasText: title }).first().click();
    await page.locator("main .cm-content").waitFor();
  };
  const log = (page) => page.evaluate(() => JSON.parse(sessionStorage.getItem("check.log") ?? "[]"));
  const openSettings = async (page) => {
    await page.locator('header button[aria-label="Settings"]').click();
    await page.locator("#settings-security").waitFor();
  };

  // 1. Note content loads nothing from another host, with nothing but the app's own checks in the way.
  {
    const { ctx, page, remote } = await open("light", 1400, "live");
    await openNote(page, "Alpha");
    await page.waitForFunction(() => document.querySelectorAll('.mermaid-block[data-state="done"], .mermaid-block[data-state="error"]').length === 2, null, { timeout: 30000 });
    await page.waitForTimeout(1500);
    const seen = await page.evaluate(() => ({
      images: [...document.querySelectorAll("main img")].map((i) => i.getAttribute("src") ?? "(no src)"),
      diagram: document.querySelector(".mermaid-block")?.dataset.state,
      diagramText: document.querySelector(".mermaid-block svg")?.innerHTML ?? "",
    }));
    check("the note shows its images and its diagram", seen.images.length >= 4 && seen.diagram === "done", JSON.stringify({ n: seen.images.length, diagram: seen.diagram }));
    check("the local image keeps its source", seen.images.some((s) => s.startsWith("data:image/gif")));
    check("no image in the note has a remote source", !seen.images.some((s) => /tracker\.example/.test(s)), seen.images.join(" | ").slice(0, 300));
    check("the diagram keeps its label, without the remote image", /label/.test(seen.diagramText) && !/tracker\.example/.test(seen.diagramText), seen.diagramText.match(/.{0,60}tracker\.example.{0,60}/)?.[0]);
    check(`the note made no request to another host (${remote.length})`, remote.length === 0, remote.join(", "));
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/note-remote-content.png` });

    // Source shows the text only.
    await page.locator("main header button", { hasText: "Source" }).click();
    await page.waitForTimeout(500);
    check("Source mode makes no request either", remote.length === 0, remote.join(", "));

    // The check can see a request: one added to the page behind the app's back is recorded.
    await page.evaluate((u) => document.body.append(Object.assign(new Image(), { src: u + "/control.png" })), REMOTE);
    await page.waitForTimeout(500);
    check("control: a request to another host is noticed", remote.length === 1 && remote[0].endsWith("/control.png"), remote.join(", "));
    await ctx.close();
  }

  // 2. #264: no safe mode switch in Settings, and no marker in the top bar.
  for (const scheme of ["light", "dark"]) {
    const { ctx, page } = await open(scheme, 1400, "source");
    await openNote(page, "Beta");
    check(`${scheme}: no safe mode marker in the top bar`, (await page.locator("header", { hasText: "Safe mode" }).count()) === 0);
    await openSettings(page);
    check(`${scheme}: no Safe mode switch in Settings`, (await page.getByRole("switch", { name: "Safe mode" }).count()) === 0);
    check(`${scheme}: Settings → Security has no Safe mode card`, (await page.locator("#settings-security h3", { hasText: "Safe mode" }).count()) === 0);
    check(`${scheme}: the theme section names the way back`, await page.locator("#settings-general").getByText("--safe-mode").first().isVisible());
    await ctx.close();
  }

  check(`no page errors (${errors.join("; ")})`, errors.length === 0);
  await browser.close();
  if (fails.length) {
    console.log(`\n${fails.length} check(s) failed.`);
    process.exit(1);
  }
  console.log("\nAll checks passed.");
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
