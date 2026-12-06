// Browser check for safe mode (#255): the switch in Settings → Security, the "Safe mode off"
// marker in the top bar, nothing typed lost when the page reloads for a switch, and note
// content that loads nothing from another host even where no policy stops it.
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   NODE_PATH=$(npm root -g) node scripts/check-safe-mode.cjs [screenshot dir]
// Exits 1 when a check fails.
//
// The dev server sends no Content-Security-Policy, so the page here is as unprotected as
// one can be: a request that note content makes is seen. What this cannot check is the
// policy itself (strict while on, `https:` for styles, images and fonts while off); that
// is set by the app for its own pages only and needs a built app (verify-hush on Windows).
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

/** Runs in the page before the app. Safe mode is kept in sessionStorage so it survives the reload a switch causes. */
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
    safe_mode: () => state("check.safe", true),
    // As the app does: turning off asks (the answer is `check.answer`), a change reloads the page.
    set_safe_mode: ({ on }) => {
      const now = state("check.safe", true);
      if (now === on) return now;
      if (!on) {
        log("asked");
        if (!state("check.answer", false)) return now;
      }
      keep("check.safe", on);
      log(`safe mode ${on ? "on" : "off"}`);
      setTimeout(() => location.reload(), 30);
      return on;
    },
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
  const marker = (page) => page.locator("header button", { hasText: "Safe mode off" });
  const toggle = (page) => page.getByRole("switch", { name: "Safe mode" });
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

  // 2. The switch and the marker.
  for (const scheme of ["light", "dark"]) {
    const { ctx, page } = await open(scheme, 1400, "source");
    await openNote(page, "Beta");
    check(`${scheme}: no marker while safe mode is on`, (await marker(page).count()) === 0);
    await openSettings(page);
    check(`${scheme}: the switch is on by default`, await toggle(page).isChecked());
    check(`${scheme}: it says what safe mode is`, await page.locator("#settings-security").getByText("Hush shows only its own code and styles.").isVisible());

    // Turning off asks; "no" leaves it on.
    await toggle(page).click();
    await page.waitForTimeout(300);
    check(`${scheme}: turning off asks`, (await log(page)).join() === "asked", (await log(page)).join());
    check(`${scheme}: Cancel leaves it on`, (await toggle(page).isChecked()) && (await marker(page).count()) === 0);

    // "Yes": off, the page reloads, and comes back to Settings → Security with the marker.
    await page.evaluate(() => sessionStorage.setItem("check.answer", "true"));
    await toggle(page).click();
    await page.waitForFunction(() => performance.getEntriesByType("navigation")[0]?.type === "reload", null, { timeout: 5000 }).catch(() => {});
    await page.locator("#settings-security").waitFor();
    await marker(page).waitFor();
    check(`${scheme}: the page reloaded for the switch`, (await page.evaluate(() => performance.getEntriesByType("navigation")[0].type)) === "reload");
    check(`${scheme}: back in Settings → Security, switch off`, !(await toggle(page).isChecked()));
    check(`${scheme}: Settings says what off means, and the way back`, await page.locator("#settings-security").getByText("--safe-mode").isVisible());
    check(`${scheme}: the marker shows`, await marker(page).isVisible());
    await page.waitForTimeout(400);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/safe-mode-off-${scheme}.png` });

    // The marker leads to the switch from anywhere.
    await page.locator('header button[aria-label="Settings"]').click();
    await openNote(page, "Beta");
    await marker(page).click();
    await page.locator("#settings-security").waitFor();
    check(`${scheme}: the marker opens Settings → Security`, await toggle(page).isVisible());

    // Turning on asks nothing and applies at once.
    await page.evaluate(() => sessionStorage.setItem("check.log", "[]"));
    await toggle(page).click();
    await page.waitForFunction(() => !document.querySelector("header .safe-mode-off") && document.querySelector("#settings-security"), null, { timeout: 5000 });
    await page.waitForTimeout(300);
    check(`${scheme}: turning on asks nothing`, (await log(page)).join() === "safe mode on", (await log(page)).join());
    check(`${scheme}: on again, marker gone`, (await toggle(page).isChecked()) && (await marker(page).count()) === 0);
    await ctx.close();
  }

  // 3. At the smallest window, the marker is on screen and the bar still holds its buttons.
  for (const scheme of ["light", "dark"]) {
    const { ctx, page } = await open(scheme, 800, "source");
    await page.evaluate(() => sessionStorage.setItem("check.safe", "false"));
    await page.reload();
    await marker(page).waitFor();
    const box = await marker(page).boundingBox();
    const lock = await page.locator("header button", { hasText: "Lock" }).boundingBox();
    const bar = await page.locator(".workspace > header").boundingBox();
    check(`${scheme}, 800 px: the marker is fully on screen`, box.x >= 0 && box.x + box.width <= 800 && box.height > 10, JSON.stringify(box));
    check(`${scheme}, 800 px: Lock is still on screen`, lock.x + lock.width <= 800, JSON.stringify(lock));
    check(`${scheme}, 800 px: the label is on one line`, box.height < 34, String(box.height));
    // Without the marker the bar is two rows (about 92 px) at this width; the marker adds none.
    check(`${scheme}, 800 px: the marker adds no row to the top bar (${Math.round(bar.height)} px)`, bar.height < 100);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/safe-mode-off-800-${scheme}.png`, clip: { x: 0, y: 0, width: 800, height: 160 } });
    await ctx.close();
  }

  // 4. Switching with text just typed loses nothing.
  {
    const { ctx, page } = await open("light", 1400, "source");
    await openNote(page, "Beta");
    await page.evaluate(() => sessionStorage.setItem("check.answer", "true"));
    await page.locator("main .cm-content").click();
    await page.keyboard.press("Control+End");
    await page.keyboard.type(" TYPED-JUST-NOW");
    // No wait for the autosave: straight to Settings and the switch.
    await openSettings(page);
    await toggle(page).click();
    await marker(page).waitFor();
    const order = await log(page);
    check("the note was saved before safe mode switched", order.indexOf("save 2") >= 0 && order.indexOf("save 2") < order.indexOf("safe mode off"), order.join(", "));
    check("the saved note has the typed text", (await page.evaluate(() => JSON.parse(sessionStorage.getItem("check.body.2") ?? '""'))).endsWith("TYPED-JUST-NOW"));
    await page.locator('header button[aria-label="Settings"]').click();
    await openNote(page, "Beta");
    check("after the reload the editor shows it", /TYPED-JUST-NOW/.test(await page.locator("main .cm-content").textContent()));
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
