// Browser check for the way from Unlock to the first note (#307): the unlock screen names
// the step that runs, the workspace shows a loading state (never a blank editor or tree)
// until the last opened note and the folders arrive, the note is requested before the other
// startup commands, and the open timings are sent once the note is shown.
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   bash scripts/browser-check.sh unlock-progress [screenshot dir]
// Runs the app's own page on mocked commands, and exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

/** Runs in the page before the app. `open_vault`, `last_opened_note` and `folders` wait for `window.__release[cmd]()`. */
function backend() {
  localStorage.setItem("hush.layout.editorMode", JSON.stringify("source"));
  localStorage.setItem("hush.layout.view", JSON.stringify("note"));
  const summary = { id: 1, folder: "docs", title: "Alpha", author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.6e12, updatedAt: 1.7e12 };
  const meta = { author: null, topic: null, rating: null, tags: [], frontmatterTags: [], attributes: [] };
  const opened = { note: { ...summary, body: "The last opened note", tags: [] }, meta, position: null };
  window.__release = {};
  const held = (cmd, value) => new Promise((done) => (window.__release[cmd] = () => done(value)));
  let unlocked = false;
  const commands = {
    vault_status: () => (unlocked ? { name: "work", path: "/v/work.hush", icon: null } : null),
    recent_vaults: () => [{ path: "/v/work.hush", name: "work", exists: true }],
    open_vault: () => { unlocked = true; return held("open_vault", { name: "work", path: "/v/work.hush", icon: null }); },
    last_opened_note: () => held("last_opened_note", opened),
    folders: () => held("folders", ["docs"]),
    folder_sizes: () => [{ path: "docs", bytes: 1000 }],
    folder_notes: ({ folder }) => (folder === "docs" ? [{ ...summary, size: 1000 }] : []),
    sidebar_view: () => "tree", sidebar_folder: () => null, sidebar_search_scope: () => "folder", sidebar_search_mode: () => "words",
    confirm_trash: () => true, graph_scope: () => null, recent_opened_collapsed: () => false, auto_lock_minutes: () => 10,
    trash_count: () => 0, trash_entries: () => [], collapsed_sections: () => [], tag_suggestions: () => [], related_notes: () => [], backlinks: () => [], outgoing_links: () => [],
    index_status: () => ({ state: "idle" }), model_status: () => ({ model: "m", readyModel: "m", load: { state: "ready" }, reduced: null }),
    search_facets: () => ({ tags: [], authors: [], topics: [], attributes: [] }), touch: () => null,
    search_notes: () => ({ hits: [], newestFirst: false, cancelled: false }),
    recent_opened_notes: () => [summary], recent_opened_count: () => 10, open_note: () => opened, restore_position: () => true,
    set_note_position: () => null, vault_icon: () => null,
    vault_shown: ({ timings }) => { window.__shown = timings; return null; },
  };
  window.__calls = [];
  const callbacks = new Map();
  const listeners = {};
  let next = 1;
  window.__emit = (event, payload) => (listeners[event] ?? []).forEach((id) => callbacks.get(id)?.({ event, id, payload }));
  window.__TAURI_INTERNALS__ = {
    transformCallback: (cb) => { const id = next++; callbacks.set(id, cb); return id; },
    invoke: async (cmd, args) => {
      if (cmd === "plugin:event|listen") { (listeners[args.event] ??= []).push(args.handler); return args.handler; }
      if (cmd.startsWith("plugin:")) return cmd === "plugin:app|version" ? "0.4.0" : 0;
      window.__calls.push(cmd);
      if (!(cmd in commands)) return [];
      return commands[cmd](args ?? {});
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok, detail = "") => { console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok ? "" : `  (${detail})`}`); if (!ok) fails.push(name); };
  const page = await (await browser.newContext({ viewport: { width: 1200, height: 800 } })).newPage();
  page.on("pageerror", (e) => fails.push(`page error: ${e.message}`));
  await page.addInitScript(backend);
  await page.goto(URL);
  const field = page.locator("input[type=password]").first();
  await field.waitFor();
  await field.fill("correct horse battery staple");
  const button = page.locator("button[type=submit]").first();
  await button.click();
  await page.evaluate(() => window.__emit("vault-opening", "passphrase"));
  await page.waitForTimeout(100);
  check("a fast step shows no text yet", (await button.textContent()).includes("Unlocking…"), await button.textContent());
  // A slow trash step.
  await page.evaluate(() => window.__emit("vault-opening", "trash"));
  await page.waitForTimeout(600);
  check("the unlock screen names the slow step", (await button.textContent()).includes("Emptying old trash…"), await button.textContent());
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/unlock-step.png` });

  await page.evaluate(() => window.__release.open_vault());
  await page.locator(".workspace").waitFor();
  await page.waitForTimeout(300);
  const main = (await page.locator("main").textContent()).replace(/\s+/g, " ");
  check("the editor area says it is loading", main.includes("Opening the last note…"), main);
  const left = (await page.locator("div.left").first().textContent()).replace(/\s+/g, " ");
  check("the tree says it is loading", left.includes("Loading the folders…"), left);
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/workspace-loading.png` });
  const before = await page.evaluate(() => window.__calls.slice(window.__calls.indexOf("open_vault") + 1));
  const waiting = ["search_facets", "sidebar_view", "recent_opened_notes", "trash_count", "auto_lock_minutes"].filter((c) => before.includes(c));
  check("only the note and the folders were requested while the note is on its way", before.includes("last_opened_note") && waiting.length === 0, before.join(","));

  await page.evaluate(() => window.__release.folders());
  await page.evaluate(() => window.__release.last_opened_note());
  await page.locator("main .cm-content", { hasText: "The last opened note" }).waitFor();
  await page.waitForFunction(() => window.__shown);
  const after = await page.evaluate(() => window.__calls.slice(window.__calls.indexOf("open_vault") + 1));
  const first = after.indexOf("last_opened_note");
  check("last_opened_note goes before the other startup commands", ["search_facets", "sidebar_view", "trash_count"].every((c) => after.indexOf(c) > first), after.join(","));
  const shown = await page.evaluate(() => window.__shown);
  check("the open timings are sent", shown.note === true && shown.totalMs >= shown.noteMs && shown.noteMs >= 0, JSON.stringify(shown));

  await browser.close();
  if (fails.length) {
    console.log(`\n${fails.length} failed:\n- ${fails.join("\n- ")}`);
    process.exit(1);
  }
  console.log("\nall checks passed");
}

main().catch((e) => { console.error(e); process.exit(1); });
