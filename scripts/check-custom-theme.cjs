// Browser check for custom themes (#256): the controls in Settings → General → Theme, a
// theme on trial and the "Keep this theme?" question with its countdown, what a theme can
// restyle without `!important`, the notice for a theme that refers to remote content, a
// switch of safe mode that unloads the theme without loading the page again, and the kept
// theme on the Unlock screen (#262).
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   bash scripts/browser-check.sh custom-theme [screenshot dir]
// Exits 1 when a check fails.
//
// The backend is mocked, so the rules of `read_theme` (safe mode, names, size) are not
// checked here: `cargo test themes` does that. The dev server sends no
// Content-Security-Policy either, so that the policy stops a theme's remote loads needs the
// built app (verify-hush on Windows). What is checked here is that a theme without remote
// content makes no request, and that the hosts of one with remote content are named.
const { chromium } = require("playwright");
const fs = require("node:fs");
const path = require("node:path");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

const NOTE = ["# Alpha", "", "Some text with a [link](https://example.com) in it.", "", "```mermaid", "flowchart TD", "  A[Start] --> B[Done]", "```", ""].join("\n");
// A 1×1 PNG, as a theme may embed one.
const PIXEL = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
// A real font, embedded the way a theme that works offline carries one.
const FONT = fs.readFileSync(path.join(__dirname, "../node_modules/@fontsource/ibm-plex-mono/files/ibm-plex-mono-latin-400-normal.woff2")).toString("base64");
const FILES = {
  // Tokens only: recolours everything.
  "tokens.css": ':root { --bg: #102030; --panel: #182838; --surface: #203040; --text: #f0e0d0; --accent: #ff8800; }\n:root[data-theme="dark"] { --bg: #201008; }',
  // Structure, without !important: order, a property the component sets, an embedded image.
  "structure.css": `[data-hush="top-bar"] { order: 5; letter-spacing: 3px; }\n[data-hush="note-row"] { height: 41px; }\n[data-hush="settings"] { background-image: url(${PIXEL}); }\n@font-face { font-family: "Theme Font"; src: url(data:font/woff2;base64,${FONT}) format("woff2"); }\n[data-hush="editor"] .cm-content { font-family: "Theme Font", monospace; }`,
  "hides-all.css": "* { display: none }",
  "online.css": '@import url("https://styles.example/base.css");\nbody { background-image: url(https://images.example/bg.png); }\n@font-face { font-family: Remote; src: url(https://fonts.example/f.woff2); }\nbody { font-family: Remote, sans-serif; }',
};

/**
 * Runs in the page before the app. Safe mode, the theme files and the stored choice are kept
 * in sessionStorage (seeded from `setup` on the first load), so they survive a reload.
 */
function backend({ note, setup }) {
  if (sessionStorage.getItem("check.seeded") === null) {
    sessionStorage.setItem("check.seeded", "1");
    for (const [key, value] of Object.entries(setup)) sessionStorage.setItem(key, JSON.stringify(value));
  }
  const refuse = (kind, message) => { throw { kind, message }; };
  const bodies = { 1: note, 2: "Beta body" };
  const summary = (id) => ({ id, folder: "docs", title: id === 1 ? "Alpha" : "Beta", author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.6e12, updatedAt: 1.7e12 });
  const meta = { author: null, topic: null, rating: null, tags: [], frontmatterTags: [], attributes: [] };
  const model = { model: "m", readyModel: "m", load: { state: "ready" }, reduced: null };
  const state = (key, initial) => JSON.parse(sessionStorage.getItem(key) ?? JSON.stringify(initial));
  const keep = (key, value) => sessionStorage.setItem(key, JSON.stringify(value));
  const log = (entry) => keep("check.log", [...state("check.log", []), entry]);
  const commands = {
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
    vault_status: () => (state("check.locked", false) ? null : { name: "work", path: "C:\\vaults\\work.hush", icon: null }),
    safe_mode: () => state("check.safe", true),
    // As the app does (src-tauri/src/themes.rs): nothing is read while safe mode is on.
    theme_state: () => {
      const safeMode = state("check.safe", true);
      return { safeMode, themes: safeMode ? [] : Object.keys(state("check.files", {})).sort(), chosen: state("check.chosen", null), paused: state("check.paused", false), folder: "C:\\Users\\me\\AppData\\Roaming\\hush\\themes" };
    },
    read_theme: ({ name }) => {
      log(`read ${name}`);
      if (state("check.safe", true)) refuse("safeModeOn", "safe mode is on; turn it off in Settings → Security to use this");
      const files = state("check.files", {});
      if (!(name in files)) refuse("theme", `the theme “${name}” is not in the themes folder`);
      return files[name];
    },
    keep_theme: ({ name }) => { log(`keep ${name}`); keep("check.chosen", name); keep("check.paused", false); return null; },
    create_starter_theme: () => { keep("check.files", { ...state("check.files", {}), "starter.css": "/* starter */" }); log("starter"); return "starter.css"; },
    open_themes_folder: () => { log("open folder"); return null; },
    // As the app does: turning off asks (the answer is `check.answer`); the page is not loaded again.
    set_safe_mode: ({ on }) => {
      const now = state("check.safe", true);
      if (now === on) return now;
      if (!on) {
        log("asked");
        if (!state("check.answer", false)) return now;
      }
      keep("check.safe", on);
      // As `AppConfig::set_safe_mode` does: going on pauses a chosen theme.
      if (on) keep("check.paused", state("check.chosen", null) !== null);
      log(`safe mode ${on ? "on" : "off"}`);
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

  /** A page with the mocked backend; `setup` seeds safe mode, the files and the stored choice. */
  async function open(setup, { scheme = "light", unlocked = true } = {}) {
    const ctx = await browser.newContext({ colorScheme: scheme, viewport: { width: 1300, height: 800 } });
    const page = await ctx.newPage();
    page.on("pageerror", (e) => errors.push(e.message));
    // Every request that leaves the dev server is recorded, and answered with nothing.
    const remote = [];
    await ctx.route((url) => !url.href.startsWith(URL) && !/^(data|blob|about):/.test(url.protocol), (route) => {
      remote.push(route.request().url());
      return route.abort();
    });
    // The countdown runs on the page's clock: the check moves it instead of waiting.
    await page.clock.install();
    await page.addInitScript(backend, { note: NOTE, setup: { "check.safe": false, "check.files": FILES, "check.locked": !unlocked, ...setup } });
    await page.addInitScript(() => localStorage.setItem("hush.layout.editorMode", JSON.stringify("live")));
    await page.goto(URL);
    if (unlocked) await page.locator(".row.folder[title=docs]").waitFor();
    else await page.locator('[data-hush="unlock"]').waitFor();
    return { ctx, page, remote };
  }
  const log = (page) => page.evaluate(() => JSON.parse(sessionStorage.getItem("check.log") ?? "[]"));
  const theme = (page) => page.evaluate(() => {
    const style = document.getElementById("hush-user-theme");
    return style ? { last: document.head.lastElementChild === style, text: style.textContent, layered: /@layer/.test(style.textContent) } : null;
  });
  const openSettings = async (page) => {
    await page.locator('header button[aria-label="Settings"]').click();
    await page.locator("#settings-general").waitFor();
  };
  const select = (page) => page.getByLabel("Custom theme");
  const question = (page) => page.locator('[data-hush="theme-keep"]');
  const shot = async (page, name) => SHOTS && (await page.screenshot({ path: `${SHOTS}/${name}.png` }));
  const color = (page, selector, property) => page.evaluate(([s, p]) => getComputedStyle(document.querySelector(s))[p], [selector, property]);

  // 1. Safe mode on: the control is there, disabled, and points to Security. No theme, whatever is stored.
  {
    const { ctx, page } = await open({ "check.safe": true, "check.chosen": "tokens.css" });
    await page.waitForTimeout(300);
    check("safe mode on: no theme in the page, with one stored", (await theme(page)) === null);
    check("safe mode on: the theme was not read", !(await log(page)).some((l) => l.startsWith("read")));
    await openSettings(page);
    await page.locator('[data-custom-themes="off"]').waitFor();
    check("safe mode on: the custom theme control is disabled", await select(page).isDisabled());
    for (const name of ["Open themes folder", "Reload", "Create starter theme"]) {
      check(`safe mode on: ${name} is disabled`, await page.getByRole("button", { name }).isDisabled());
    }
    const hint = page.locator('[data-custom-themes="off"] p', { hasText: "safe mode off" });
    check("safe mode on: it says why, and where to change it", (await hint.count()) === 1 && (await hint.getByRole("link", { name: "Settings → Security" }).count()) === 1);
    await shot(page, "theme-safe-mode-on");
    await ctx.close();
  }

  // 2. Safe mode off: a theme of tokens recolours the app; it is on trial until kept.
  for (const scheme of ["light", "dark"]) {
    const { ctx, page, remote } = await open({}, { scheme });
    await page.locator(".row.folder[title=docs]").click();
    await page.locator(".row.note", { hasText: "Alpha" }).first().click();
    await page.locator("main .cm-content").waitFor();
    await page.waitForFunction(() => document.querySelector('.mermaid-block[data-state="done"]'), null, { timeout: 30000 });
    const before = {
      bg: await color(page, "body", "backgroundColor"),
      text: await color(page, "main .cm-content", "color"),
      diagram: await page.evaluate(() => document.querySelector(".mermaid-block svg")?.outerHTML ?? ""),
    };
    await openSettings(page);
    await page.locator('[data-custom-themes="on"]').waitFor();
    check(`${scheme}: the themes in the folder are listed`, (await select(page).locator("option").allTextContents()).join() === ["None", ...Object.keys(FILES).sort()].join());
    await select(page).selectOption("tokens.css");
    await question(page).waitFor();
    const applied = await theme(page);
    check(`${scheme}: the theme is one <style id="hush-user-theme">, last in <head>, outside any layer`, !!applied && applied.last && !applied.layered && applied.text === FILES["tokens.css"]);
    const want = scheme === "dark" ? "rgb(32, 16, 8)" : "rgb(16, 32, 48)";
    check(`${scheme}: the page has the theme's background`, (await color(page, "body", "backgroundColor")) === want, await color(page, "body", "backgroundColor"));
    check(`${scheme}: the question names the theme and counts down from 15`, /tokens\.css/.test(await question(page).innerText()) && (await question(page).locator(".seconds").innerText()) === "15");
    check(`${scheme}: no hosts are named for a theme without remote content`, !/internet/.test(await question(page).innerText()));
    check(`${scheme}: nothing is stored while on trial`, !(await log(page)).some((l) => l.startsWith("keep")));
    await page.clock.runFor(5000);
    check(`${scheme}: five seconds later it says 10`, (await question(page).locator(".seconds").innerText()) === "10");
    if (scheme === "light") await shot(page, "theme-keep-question");
    await question(page).getByRole("button", { name: "Keep theme" }).click();
    await question(page).waitFor({ state: "detached" });
    check(`${scheme}: keeping stores the choice`, (await log(page)).includes("keep tokens.css"));
    await page.clock.runFor(20000);
    check(`${scheme}: a kept theme stays after the countdown would have ended`, (await theme(page))?.text === FILES["tokens.css"]);
    check(`${scheme}: the control shows the theme in use`, (await select(page).inputValue()) === "tokens.css");

    // Back in the note: the editor and the diagram follow, with no restart.
    await page.locator('header button[aria-label="Settings"]').click();
    await page.locator("main .cm-content").waitFor();
    check(`${scheme}: the editor's text has the theme's colour`, (await color(page, "main .cm-content", "color")) === "rgb(240, 224, 208)" && before.text !== "rgb(240, 224, 208)", await color(page, "main .cm-content", "color"));
    await page.waitForFunction((old) => { const svg = document.querySelector('.mermaid-block[data-state="done"] svg'); return svg && svg.outerHTML !== old; }, before.diagram, { timeout: 30000 }).catch(() => {});
    const diagram = await page.evaluate(() => document.querySelector(".mermaid-block svg")?.outerHTML ?? "");
    check(`${scheme}: the diagram is drawn again in the theme's colours`, /#ff8800|#f0e0d0|#203040|#182838/i.test(diagram) && diagram !== before.diagram, diagram.match(/fill:#[0-9a-f]{6}/gi)?.slice(0, 4).join(" "));
    await page.locator('header button[aria-pressed]', { hasText: "Graph" }).click();
    await page.locator('[data-hush="graph"]').waitFor();
    await page.waitForTimeout(400);
    await page.locator('header button[aria-pressed]', { hasText: "Graph" }).click();
    if (scheme === "light") await shot(page, "theme-tokens-note");
    check(`${scheme}: a theme without remote content made no request to another host`, remote.length === 0, remote.join(", "));

    // None removes it at once.
    await openSettings(page);
    await select(page).selectOption("");
    await page.waitForFunction(() => !document.getElementById("hush-user-theme"));
    check(`${scheme}: None removes the theme and stores that`, (await log(page)).at(-1) === "keep null" && (await color(page, "body", "backgroundColor")) === before.bg);
    await ctx.close();
  }

  // 3. Structure: rules for parts of the app win without !important.
  {
    const { ctx, page, remote } = await open({});
    await page.locator(".row.folder[title=docs]").click();
    await page.locator(".row.note", { hasText: "Alpha" }).first().click();
    await page.locator("main .cm-content").waitFor();
    const rowBefore = await color(page, '[data-hush="note-row"]', "height");
    await openSettings(page);
    await page.locator('[data-custom-themes="on"]').waitFor();
    await select(page).selectOption("structure.css");
    await question(page).waitFor();
    check("structure: no !important in the theme", !/!important/.test(FILES["structure.css"]));
    check("structure: the top bar takes order and letter-spacing", (await color(page, '[data-hush="top-bar"]', "order")) === "5" && (await color(page, '[data-hush="top-bar"]', "letterSpacing")) === "3px");
    check("structure: a note row takes the height, over the component's own", (await color(page, '[data-hush="note-row"]', "height")) === "41px" && rowBefore !== "41px", `${rowBefore} -> ${await color(page, '[data-hush="note-row"]', "height")}`);
    check("structure: an embedded image is used", /^url\("data:image\/png/.test(await color(page, '[data-hush="settings"]', "backgroundImage")));
    await question(page).getByRole("button", { name: "Keep theme" }).click();
    await page.locator('header button[aria-label="Settings"]').click();
    await page.locator("main .cm-content").waitFor();
    check("structure: the editor takes the font family", /Theme Font/.test(await color(page, "main .cm-content", "fontFamily")), await color(page, "main .cm-content", "fontFamily"));
    const font = await page.evaluate(async () => {
      await document.fonts.load('14px "Theme Font"');
      return [...document.fonts].filter((f) => f.family.replace(/"/g, "") === "Theme Font").map((f) => f.status).join();
    });
    check("structure: the font embedded as a data: @font-face is loaded", font === "loaded", font);
    check("structure: no request to another host", remote.length === 0, remote.join(", "));
    await shot(page, "theme-structure");
    await ctx.close();
  }

  // 4. A theme that hides everything undoes itself; so does one the user declines.
  {
    const { ctx, page } = await open({});
    await openSettings(page);
    await page.locator('[data-custom-themes="on"]').waitFor();
    await select(page).selectOption("hides-all.css");
    await page.waitForFunction(() => document.getElementById("hush-user-theme"));
    check("hides-all: nothing is visible, the question included", !(await question(page).isVisible()) && !(await page.locator('[data-hush="top-bar"]').isVisible()));
    await page.clock.runFor(14000);
    check("hides-all: still applied after 14 seconds", (await theme(page)) !== null);
    await page.clock.runFor(1500);
    await page.waitForFunction(() => !document.getElementById("hush-user-theme"));
    check("hides-all: gone after 15 seconds without an answer", await page.locator('[data-hush="top-bar"]').isVisible());
    check("hides-all: the stored choice is none", (await log(page)).at(-1) === "keep null" && !(await log(page)).includes("keep hides-all.css"));
    check("hides-all: the control is back on None, the question is gone", (await select(page).inputValue()) === "" && (await question(page).count()) === 0);

    await select(page).selectOption("tokens.css");
    await question(page).waitFor();
    await question(page).getByRole("button", { name: "Remove it" }).click();
    await page.waitForFunction(() => !document.getElementById("hush-user-theme"));
    check("declined: the theme is removed at once and not stored", !(await log(page)).includes("keep tokens.css"));
    await ctx.close();
  }

  // 5. A theme that refers to remote content: the question names the hosts and says they are not loaded. Reload puts an edited file on trial again.
  {
    const { ctx, page, remote } = await open({});
    await openSettings(page);
    await page.locator('[data-custom-themes="on"]').waitFor();
    await select(page).selectOption("online.css");
    await question(page).waitFor();
    const text = await question(page).innerText();
    check("online: the question names the hosts and says Hush does not load them", /refers to content on the internet \(fonts\.example, images\.example, styles\.example\)\. Hush does not\s+load it\./.test(text) && !/send what is on/.test(text), text);
    await page.waitForTimeout(500);
    // The dev server has no policy, so here the requests are made (and aborted by this check):
    // in the app the policy stops them. That part needs the built app.
    void remote;
    await shot(page, "theme-online-question");
    await question(page).getByRole("button", { name: "Keep theme" }).click();
    await question(page).waitFor({ state: "detached" });

    await page.evaluate(() => {
      const files = JSON.parse(sessionStorage.getItem("check.files"));
      files["online.css"] = "body { letter-spacing: 1px; }";
      sessionStorage.setItem("check.files", JSON.stringify(files));
    });
    await page.getByRole("button", { name: "Reload" }).click();
    await question(page).waitFor();
    check("reload: the edited file is applied and on trial again", (await theme(page))?.text === "body { letter-spacing: 1px; }" && !/internet/.test(await question(page).innerText()));
    await page.clock.runFor(16000);
    await page.waitForFunction(() => !document.getElementById("hush-user-theme"));
    check("reload: without an answer the theme goes, although it was kept before", (await log(page)).at(-1) === "keep null");

    await page.getByRole("button", { name: "Create starter theme" }).click();
    await page.locator('[data-custom-themes="on"] [role="status"]', { hasText: "starter.css" }).waitFor();
    check("starter: the new file is in the list", (await select(page).locator("option").allTextContents()).includes("starter.css"));
    await page.getByRole("button", { name: "Open themes folder" }).click();
    await page.waitForTimeout(100);
    check("the folder button asks the app to open the folder", (await log(page)).includes("open folder"));
    await ctx.close();
  }

  // 6. A kept theme is applied from the start, without a question, on the Unlock screen too (#262).
  {
    const { ctx, page, remote } = await open({ "check.chosen": "tokens.css" }, { unlocked: false });
    await page.waitForFunction(() => document.getElementById("hush-user-theme"));
    check("unlock screen: the kept theme is applied", (await theme(page))?.text === FILES["tokens.css"]);
    check("unlock screen: the page has the theme's background", (await color(page, "body", "backgroundColor")) !== "rgb(246, 246, 243)", await color(page, "body", "backgroundColor"));
    check("unlock screen: no question for a theme that was kept", (await question(page).count()) === 0);
    check("unlock screen: no request to another host", remote.length === 0, remote.join(", "));
    await shot(page, "theme-unlock-screen");
    await ctx.close();
  }
  // With safe mode on the Unlock screen has no theme and reads none.
  {
    const { ctx, page } = await open({ "check.chosen": "tokens.css", "check.safe": true }, { unlocked: false });
    await page.waitForTimeout(500);
    check("unlock screen, safe mode on: no theme element with a theme stored", (await theme(page)) === null);
    check("unlock screen, safe mode on: the theme was not read", !(await log(page)).some((l) => l.startsWith("read")));
    await ctx.close();
  }
  {
    const { ctx, page } = await open({ "check.chosen": "tokens.css" });
    await page.waitForFunction(() => document.getElementById("hush-user-theme"));
    check("after unlock: the kept theme is applied", (await theme(page))?.text === FILES["tokens.css"]);
    check("after unlock: no question for a theme that was kept", (await question(page).count()) === 0);
    await openSettings(page);
    check("after unlock: the control shows it", (await select(page).inputValue()) === "tokens.css");
    await ctx.close();
  }
  // Safe mode was on in between: the choice is offered, not applied.
  {
    const { ctx, page } = await open({ "check.chosen": "tokens.css", "check.paused": true });
    await page.waitForTimeout(300);
    check("paused: the theme is not applied by itself", (await theme(page)) === null);
    await openSettings(page);
    await page.locator("[data-paused-theme]").waitFor();
    check("paused: Settings names the last theme and the control is on None", /tokens\.css/.test(await page.locator("[data-paused-theme]").innerText()) && (await select(page).inputValue()) === "");
    await select(page).selectOption("tokens.css");
    await question(page).waitFor();
    check("paused: choosing it again asks the keep question", true);
    await ctx.close();
  }
  // Turning safe mode on with a theme applied removes it at once; turning it off again does not bring it back.
  {
    const { ctx, page } = await open({ "check.chosen": "tokens.css", "check.answer": true });
    await page.waitForFunction(() => document.getElementById("hush-user-theme"));
    await openSettings(page);
    const toggle = page.getByRole("switch", { name: "Safe mode" });
    await page.evaluate(() => (window.__sameDocument = true));
    await toggle.click();
    await page.waitForFunction(() => JSON.parse(sessionStorage.getItem("check.log") ?? "[]").includes("safe mode on") && !document.getElementById("hush-user-theme"));
    await page.locator('[data-custom-themes="off"]').waitFor();
    const reads = (await log(page)).filter((l) => l.startsWith("read")).length;
    check("safe mode turned on: the theme is gone from the page", (await theme(page)) === null);
    check("safe mode turned on: the stored choice is kept", (await page.evaluate(() => JSON.parse(sessionStorage.getItem("check.chosen")))) === "tokens.css");
    await toggle.click();
    await page.waitForFunction(() => JSON.parse(sessionStorage.getItem("check.log") ?? "[]").includes("safe mode off"));
    await page.locator("[data-paused-theme]").waitFor();
    check("safe mode switched twice: the page was never loaded again", (await page.evaluate(() => window.__sameDocument)) === true);
    check("safe mode off again: the theme is offered, not applied or read", (await theme(page)) === null && (await log(page)).filter((l) => l.startsWith("read")).length === reads);
    await ctx.close();
  }
  // The file is gone.
  {
    const { ctx, page } = await open({ "check.chosen": "gone.css" });
    const notice = page.locator('[data-hush="theme-notice"]');
    await notice.waitFor();
    check("missing file: a notice names it, and the app works", /gone\.css/.test(await notice.innerText()) && (await page.locator(".row.folder[title=docs]").isVisible()));
    check("missing file: no theme, and the stored choice is none", (await theme(page)) === null && (await log(page)).includes("keep null"));
    await shot(page, "theme-missing-file");
    await notice.getByRole("button", { name: "OK" }).click();
    check("missing file: the notice can be dismissed", (await notice.count()) === 0);
    await ctx.close();
  }

  check(`no page errors (${errors.length})`, errors.length === 0, errors.slice(0, 3).join(" | "));
  await browser.close();
  console.log(fails.length ? `\n${fails.length} check(s) failed.` : "\nAll checks passed.");
  process.exit(fails.length ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
