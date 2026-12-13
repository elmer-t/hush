// Browser check for locking and closing (#306): the notes disappear the moment Lock is
// clicked, auto-lock announces itself or the window is closed, while the backend call is
// still held open, and the screen says which step runs. Saves made during it still arrive.
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   bash scripts/browser-check.sh lock-screen [screenshot dir]
// Runs the app's own page on mocked commands, and exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

/** Runs in the page before the app. `lock_vault` and `exit_app` never answer: the vault is "held". */
function backend() {
  localStorage.setItem("hush.layout.editorMode", JSON.stringify("source"));
  const summary = { id: 1, folder: "docs", title: "Alpha", author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.6e12, updatedAt: 1.7e12 };
  const meta = { author: null, topic: null, rating: null, tags: [], frontmatterTags: [], attributes: [] };
  const opened = { note: { ...summary, body: "SECRET-TEXT of the open note", tags: [] }, meta, position: null };
  const never = () => new Promise(() => {});
  const commands = {
    vault_status: () => ({ name: "work", path: "C:\\vaults\\work.hush", icon: null }),
    recent_vaults: () => [], folders: () => ["docs"], folder_sizes: () => [{ path: "docs", bytes: 1000 }],
    folder_notes: ({ folder }) => (folder === "docs" ? [{ ...summary, size: 1000 }] : []),
    sidebar_view: () => "tree", sidebar_folder: () => null, sidebar_search_scope: () => "folder", sidebar_search_mode: () => "words",
    confirm_trash: () => true, graph_scope: () => null, recent_opened_collapsed: () => false, auto_lock_minutes: () => 10,
    trash_count: () => 0, trash_entries: () => [], collapsed_sections: () => [], tag_suggestions: () => [], related_notes: () => [], backlinks: () => [], outgoing_links: () => [],
    index_status: () => ({ state: "idle" }), model_status: () => ({ model: "m", readyModel: "m", load: { state: "ready" }, reduced: null }),
    search_facets: () => ({ tags: [], authors: [], topics: [], attributes: [] }), touch: () => null,
    last_opened_note: () => opened, recent_opened_notes: () => [summary], recent_opened_count: () => 10,
    search_notes: () => ({ hits: [], newestFirst: false, cancelled: false }),
    open_note: () => opened, restore_position: () => true, set_note_position: () => null, vault_icon: () => null,
    save_note: ({ body }) => { window.__saves.push(body); return window.__saveHeld ? never() : { summary, meta }; },
    stop_for_lock: () => { window.__calls.push("stop_for_lock"); return null; },
    lock_vault: (args) => { window.__calls.push("lock_vault"); window.__lockArgs = args; return never(); },
    exit_app: (args) => { window.__calls.push("exit_app"); window.__exitArgs = args; return never(); },
  };
  window.__saves = [];
  window.__calls = [];
  window.__saveHeld = false;
  // Events: listeners by event name, so the check can emit as the backend would.
  const callbacks = new Map();
  const listeners = {};
  let next = 1;
  window.__emit = (event, payload) => (listeners[event] ?? []).forEach((id) => callbacks.get(id)?.({ event, id, payload }));
  window.__TAURI_INTERNALS__ = {
    transformCallback: (cb) => { const id = next++; callbacks.set(id, cb); return id; },
    invoke: async (cmd, args) => {
      if (cmd === "plugin:event|listen") { (listeners[args.event] ??= []).push(args.handler); return args.handler; }
      if (cmd.startsWith("plugin:")) return cmd === "plugin:app|version" ? "0.4.0" : 0;
      if (!(cmd in commands)) return [];
      return commands[cmd](args ?? {});
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

/** Whether any note text is visible, and what the closing screen says. Measured in the frame after `action`. */
function state() {
  const ws = document.querySelector(".workspace");
  const screen = document.querySelector("[data-hush=closing]");
  return {
    workspaceVisible: !!ws && getComputedStyle(ws).visibility !== "hidden",
    workspaceInert: !!ws?.inert,
    editorMounted: !!document.querySelector("main .cm-content"),
    screen: screen?.textContent.replace(/\s+/g, " ").trim() ?? null,
  };
}

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok, detail = "") => { console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok ? "" : `  (${detail})`}`); if (!ok) fails.push(name); };
  const fresh = async () => {
    const page = await (await browser.newContext({ viewport: { width: 1200, height: 800 } })).newPage();
    page.on("pageerror", (e) => fails.push(`page error: ${e.message}`));
    await page.addInitScript(backend);
    await page.goto(URL);
    await page.locator("main .cm-content", { hasText: "SECRET-TEXT" }).waitFor();
    return page;
  };
  /** Runs `act` in the page and reads the state in the next animation frame: what the user sees in one frame. */
  const oneFrameAfter = (page, act) =>
    page.evaluate(`new Promise((done) => { (${act})(); requestAnimationFrame(() => done((${state})())); })`);

  // Lock button, with an unsaved edit and the lock call held open.
  let page = await fresh();
  await page.locator("main .cm-content").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type(" EDIT");
  let s = await oneFrameAfter(page, () => [...document.querySelectorAll("header button")].find((b) => b.textContent.includes("Lock"))?.click());
  check("Lock: notes hidden within one frame", !s.workspaceVisible && s.workspaceInert && s.screen?.includes("Locking the vault"), JSON.stringify(s));
  await page.waitForFunction(() => window.__calls.includes("lock_vault"));
  s = await page.evaluate(state);
  check("Lock: stops the search before saving, then locks", (await page.evaluate(() => window.__calls.join(","))) === "stop_for_lock,lock_vault");
  check("Lock: the pending edit was saved while hidden", (await page.evaluate(() => window.__saves.at(-1) ?? "")).endsWith(" EDIT"));
  check("Lock: the editor is still mounted (hidden)", s.editorMounted && !s.workspaceVisible, JSON.stringify(s));
  check("Lock: says it waits for background work", s.screen?.includes("Waiting for background work"), JSON.stringify(s));
  check("Lock: sends the frontend timings", await page.evaluate(() => typeof window.__lockArgs?.frontend?.saveMs === "number"));
  await page.evaluate(() => window.__emit("vault-locking", { reason: "manual", step: "close", timings: null }));
  s = await page.evaluate(state);
  check("Lock: names the backend step", s.screen?.includes("Closing the vault"), JSON.stringify(s));
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/lock-screen.png` });
  await page.context().close();

  // Auto-lock: the backend announces it before it waits for the vault.
  page = await fresh();
  s = await oneFrameAfter(page, () => window.__emit("vault-locking", { reason: "idle", step: "start", timings: null }));
  check("auto-lock: notes hidden within one frame", !s.workspaceVisible && s.screen?.includes("Locking the vault"), JSON.stringify(s));
  await page.evaluate(() => window.__emit("vault-locking", { reason: "idle", step: "wait", timings: null }));
  s = await page.evaluate(state);
  check("auto-lock: a held vault shows 'Waiting for…'", s.screen?.includes("Waiting for background work"), JSON.stringify(s));
  await page.evaluate(() => window.__emit("vault-locking", { reason: "idle", step: "cancelled", timings: null }));
  s = await page.evaluate(state);
  check("auto-lock: backing off shows the note again", s.workspaceVisible && !s.screen, JSON.stringify(s));
  // The lock goes through: the page reloads to the unlock screen with the timings.
  await page.evaluate(() => window.__emit("vault-locking", { reason: "idle", step: "start", timings: null }));
  await page.evaluate(() => window.__emit("vault-locking", { reason: "idle", step: null, timings: { waitMs: 1500, relatedMs: 2, closeMs: 30 } }));
  await page.evaluate(() => { window.__TAURI_INTERNALS__.invoke = async (cmd) => (cmd === "vault_status" ? null : cmd.startsWith("plugin:") ? 0 : []); window.__emit("vault-locked", "idle"); });
  await page.waitForURL(/locked=idle/);
  check("auto-lock: the timings reach the unlock screen", decodeURIComponent(page.url()).includes("waiting for background work 1.5 s"), page.url());
  await page.context().close();

  // Closing the window, with the save held open.
  page = await fresh();
  await page.locator("main .cm-content").click();
  await page.keyboard.type("X");
  await page.evaluate(() => (window.__saveHeld = true));
  s = await oneFrameAfter(page, () => window.__emit("close-requested", null));
  check("close: notes hidden within one frame", !s.workspaceVisible && s.screen?.includes("Closing Hush") && s.screen.includes("Saving the open note"), JSON.stringify(s));
  check("close: doesn't quit before the save answers", !(await page.evaluate(() => window.__calls.includes("exit_app"))));
  await page.context().close();

  await browser.close();
  if (fails.length) {
    console.log(`\n${fails.length} failed:\n- ${fails.join("\n- ")}`);
    process.exit(1);
  }
  console.log("\nall checks passed");
}

main().catch((e) => { console.error(e); process.exit(1); });
