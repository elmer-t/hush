// Browser check for the Settings layout: section menu, active section, the model in use,
// compacting, checking and repairing the vault (Storage) and the third-party notices under About.
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright: `node scripts/check-settings.cjs [screenshot dir]`.
// Mounts Settings alone through src/lib/checks/settings-harness.svelte.ts with mocked commands,
// and exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

function mocks() {
  const model = (id, name, extra) => ({
    id, name, licence: "Apache-2.0", licenceUrl: "", dims: 384, maxTokens: 512, bundled: false, size: 90e6,
    host: "huggingface.co", availability: { state: "available", bytes: 90e6, downloaded: true }, rate: null, gpu: false, ...extra,
  });
  const status = { model: "e5-small", readyModel: "e5-small", load: { state: "ready" }, reduced: null };
  const replies = {
    auto_lock_minutes: 10, default_author: "Elmer", trash_days: 30, confirm_trash: true, recent_opened_count: 10, restore_position: true,
    index_all_cores: false, memory_security: { on: false, active: false },
    gpu_status: { adapters: [], best: null, enabled: true, model: "e5-small", device: "cpu", reason: null, gpuModel: "e5-small-fp16" },
    model_status: status, index_status: { state: "idle" }, model_downloads: [],
    model_overview: {
      status, model: "e5-small", notes: 12000, defaultRate: 1.4,
      models: [
        model("e5-small", "multilingual-e5-small (int8)", { bundled: true, availability: { state: "available", bytes: 118e6, downloaded: false }, rate: 1.39 }),
        model("e5-small-fp16", "multilingual-e5-small (fp16, GPU)", { gpu: true }),
        model("bge-m3", "BGE-M3", { availability: { state: "missing", file: "model.onnx" }, size: 560e6, dims: 1024 }),
      ],
    },
    tag_list: [{ tag: "work", notes: 120, description: "Work notes" }, { tag: "journal", notes: 40, description: "" }],
    "plugin:app|version": "0.1.0",
    third_party_notices:
      "# Third-party notices\n\n## Summary\n\n| Licence | Rust crates | npm packages |\n|---|---:|---:|\n| MIT | 391 | 59 |\n| ISC | 23 | 20 |\n| MPL-2.0 | 5 | 0 |\n| OFL-1.1 | 0 | 3 |\n\n## Native libraries, fonts and models\n\n### SQLCipher (community edition)\n\n~~~~text\nCopyright (c) 2008-2020 Zetetic LLC\nAll rights reserved.\n~~~~\n".repeat(3),
    suggestion_threshold: { model: "e5-small", threshold: null, default: 0.8 }, tag_training: [], folders: [], recent_vaults: [],
  };
  let compacted = false;
  const space = () => compacted
    ? { fileBytes: 6.3e9, reclaimableBytes: 0, trashNotes: 0, trashTextBytes: 0, neededBytes: 6.9e9, incremental: true, worthCompacting: false }
    : { fileBytes: 15.2e9, reclaimableBytes: 8.9e9, trashNotes: 1240, trashTextBytes: 310e6, neededBytes: 7.0e9, incremental: false, worthCompacting: true };
  const calls = {
    // This run of Hush started with wiping off; the saved choice follows the switch.
    set_memory_security: async (args) => ({ on: args.on, active: false }),
    vault_space: async () => space(),
    // Held until the check lets it finish, like the real command holding the vault.
    compact_vault: () => new Promise((done) => (window.__finishCompaction = () => {
      compacted = true;
      done({ beforeBytes: 15.2e9, afterBytes: 6.3e9, millis: 252_000 });
    })),
    // Held the same way. The check finds a damaged search index (#333) until it is rebuilt.
    check_vault: () => new Promise((done) => (window.__finishTask = () => done({
      verdict: window.__rebuilt ? "healthy" : "searchIndex", stopped: false, skipped: [], notesRead: 812345, notesTotal: 812345,
      pages: [], notes: [], structure: [], millis: 1_325_000,
      searchIndex: window.__rebuilt ? [] : ["malformed inverted index for FTS5 table main.notes_fts"],
    }))),
    rebuild_search_index: () => new Promise((done) => (window.__finishTask = (stopped) => {
      window.__rebuilt = !stopped;
      done(stopped ? null : { notes: 812345, millis: 1_500_000 });
    })),
    stop_vault_task: async () => window.__finishTask(true),
  };
  window.__TAURI_INTERNALS__ = {
    invoke: async (cmd, args) => (cmd.startsWith("plugin:event|") ? 1 : cmd in calls ? calls[cmd](args) : cmd in replies ? structuredClone(replies[cmd]) : null),
    transformCallback: () => 0,
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok) => { console.log(`${ok ? "ok  " : "FAIL"} ${name}`); if (!ok) fails.push(name); };
  for (const [scheme, width] of [["light", 1000], ["dark", 1000], ["light", 560]]) {
    const page = await (await browser.newContext({ colorScheme: scheme, viewport: { width: width + 40, height: 800 } })).newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await page.addInitScript(mocks);
    await page.goto(URL);
    await page.waitForTimeout(1000);
    await page.evaluate(() => import("/src/lib/checks/settings-harness.svelte.ts"));
    // Only errors from Settings count, not from the app page the harness replaces.
    errors.length = 0;
    await page.evaluate((w) => window.__mountSettings(w), width);
    await page.waitForSelector(".in-use");
    const tag = `${scheme} ${width}px`;
    const current = () => page.evaluate(() => document.querySelector('.menu a[aria-current="true"]')?.textContent.trim());
    check(`${tag}: eight menu entries`, (await page.locator(".menu a").count()) === 8);
    check(`${tag}: eight section headers`, (await page.locator(".sections > section > h2").count()) === 8);
    check(`${tag}: General active at the top`, /General/.test(await current()));
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/top-${scheme}-${width}.png` });
    const security = page.locator("#settings-security");
    const wipe = security.getByLabel(/Wipe decrypted vault data/);
    check(`${tag}: memory wiping off by default`, !(await wipe.isChecked()));
    check(`${tag}: no restart note before a change`, (await security.getByText(/Restart Hush/).count()) === 0);
    await wipe.check();
    await security.getByText("Restart Hush to turn memory wiping on.").waitFor();
    check(`${tag}: turning it on asks for a restart`, true);
    if (SHOTS) await security.screenshot({ path: `${SHOTS}/security-${scheme}-${width}.png` });
    await wipe.uncheck();
    await page.waitForTimeout(200);
    check(`${tag}: turning it back off drops the note`, (await security.getByText(/Restart Hush/).count()) === 0);
    await page.click('.menu a[href="#model-settings"]');
    await page.waitForTimeout(1200);
    const gap = await page.evaluate(() => document.getElementById("model-settings").getBoundingClientRect().top - document.getElementById("scroller").getBoundingClientRect().top);
    check(`${tag}: menu click scrolls to Model (top ${gap.toFixed(0)} px)`, gap >= 0 && gap < 160);
    check(`${tag}: Model active after the click`, /Model/.test(await current()));
    check(`${tag}: menu still visible`, await page.locator(".menu").isVisible() && (await page.locator(".menu").boundingBox()).y >= 0);
    check(`${tag}: one model row marked in use`, (await page.locator('.models li[aria-current="true"]').count()) === 1);
    check(`${tag}: in-use row is e5-small`, /e5-small \(int8\)/.test(await page.locator('.models li[aria-current="true"]').textContent()));
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/model-${scheme}-${width}.png` });
    await page.mouse.move(width / 2, 400);
    await page.mouse.wheel(0, 5000);
    await page.waitForTimeout(600);
    check(`${tag}: wheel to the bottom lights About`, /About/.test(await current()));
    check(`${tag}: About shows the version`, /Hush 0\.1\.0/.test(await page.locator("#settings-about h3").first().textContent()));
    check(`${tag}: notices hidden until asked`, (await page.locator("pre.notices").count()) === 0);
    await page.click("text=Show third-party notices");
    await page.waitForSelector("pre.notices");
    check(`${tag}: licence summary has four rows`, (await page.locator(".families tbody tr").count()) === 4);
    check(`${tag}: notices text shown`, /Zetetic LLC/.test(await page.locator("pre.notices").textContent()));
    check(`${tag}: button says Hide`, (await page.locator('#settings-about button[aria-expanded="true"]').count()) === 1);
    await page.evaluate(() => document.getElementById("settings-about").scrollIntoView());
    await page.waitForTimeout(300);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/about-${scheme}-${width}.png` });
    const storage = page.locator("#settings-storage");
    const button = storage.getByRole("button", { name: "Compact now" });
    check(`${tag}: storage shows the sizes`, /15 GB/.test(await storage.textContent()) && /8\.9 GB/.test(await storage.textContent()));
    check(`${tag}: trash hint shown`, /Empty the trash first/.test(await storage.textContent()));
    check(`${tag}: Compact now enabled`, await button.isEnabled());
    if (SHOTS) await storage.screenshot({ path: `${SHOTS}/storage-${scheme}-${width}.png` });
    const repair = storage.locator(".repair");
    check(`${tag}: check and rebuild offered`, await repair.getByRole("button", { name: "Check vault" }).isEnabled() && await repair.getByRole("button", { name: "Rebuild search index" }).isEnabled());
    if (width === 1000) {
      const task = page.locator('dialog[aria-labelledby="task-title"]');
      await repair.getByRole("button", { name: "Check vault" }).click();
      await task.waitFor({ state: "visible" });
      check(`${tag}: check dialog is modal`, await task.evaluate((d) => d.open && d.matches(":modal")) && /Checking the vault/.test(await task.textContent()));
      await page.keyboard.press("Escape");
      check(`${tag}: Escape doesn't close the check`, await task.isVisible());
      if (SHOTS) await page.screenshot({ path: `${SHOTS}/checking-${scheme}-${width}.png` });
      await page.evaluate(() => window.__finishTask());
      await task.waitFor({ state: "hidden" });
      await repair.getByText(/The search index is damaged\. Nothing else is damaged\./).waitFor();
      check(`${tag}: damaged index reported with the notes read`, /812,345 of 812,345 notes were read/.test(await repair.textContent()) && /malformed inverted index/.test(await repair.textContent()));
      check(`${tag}: four parts listed`, (await repair.locator(".parts > div").count()) === 4 && /Checked in 22:05/.test(await repair.textContent()));
      if (SHOTS) await repair.screenshot({ path: `${SHOTS}/check-damaged-${scheme}-${width}.png` });
      await repair.getByRole("button", { name: "Rebuild search index" }).click();
      await task.waitFor({ state: "visible" });
      check(`${tag}: rebuild dialog names the rebuild`, /Rebuilding the search index/.test(await task.textContent()));
      if (SHOTS) await page.screenshot({ path: `${SHOTS}/rebuilding-${scheme}-${width}.png` });
      await task.getByRole("button", { name: "Stop" }).click();
      await task.waitFor({ state: "hidden" });
      await repair.getByText("Rebuilding was stopped. The search index is as it was.").waitFor();
      check(`${tag}: a stopped rebuild keeps the check result`, /The search index is damaged/.test(await repair.textContent()));
      await repair.getByRole("button", { name: "Rebuild search index" }).click();
      await task.waitFor({ state: "visible" });
      await page.evaluate(() => window.__finishTask(false));
      await task.waitFor({ state: "hidden" });
      await repair.getByText("Search index rebuilt from 812,345 notes in 25:00.").waitFor();
      check(`${tag}: a rebuild drops the old check result`, !/The search index is damaged/.test(await repair.textContent()));
      await repair.getByRole("button", { name: "Check vault" }).click();
      await task.waitFor({ state: "visible" });
      await page.evaluate(() => window.__finishTask());
      await repair.getByText(/No damage found\./).waitFor();
      check(`${tag}: healthy after the rebuild`, (await repair.locator(".parts .error").count()) === 0);
      if (SHOTS) await repair.screenshot({ path: `${SHOTS}/check-healthy-${scheme}-${width}.png` });
      await button.click();
      const dialog = page.locator('dialog[aria-labelledby="compacting-title"]');
      await dialog.waitFor({ state: "visible" });
      await page.waitForTimeout(2200);
      check(`${tag}: busy dialog is modal`, await dialog.evaluate((d) => d.open && d.matches(":modal")));
      check(`${tag}: elapsed time counts (${await dialog.locator(".elapsed").textContent()})`, /^0:0[1-3]$/.test(await dialog.locator(".elapsed").textContent()));
      await page.keyboard.press("Escape");
      check(`${tag}: Escape doesn't close it`, await dialog.isVisible());
      if (SHOTS) await page.screenshot({ path: `${SHOTS}/compacting-${scheme}-${width}.png` });
      await page.evaluate(() => window.__finishCompaction());
      await dialog.waitFor({ state: "hidden" });
      await page.waitForTimeout(300);
      const text = await storage.textContent();
      check(`${tag}: result shown`, /Compacted: 15 GB → 6\.3 GB in 4:12/.test(text));
      check(`${tag}: nothing left to compact`, !(await button.isEnabled()) && /Nothing to give back/.test(text));
      if (SHOTS) await storage.screenshot({ path: `${SHOTS}/storage-done-${scheme}-${width}.png` });
    }
    await page.mouse.wheel(0, -100000);
    await page.waitForTimeout(600);
    check(`${tag}: wheel back up lights General`, /General/.test(await current()));
    check(`${tag}: no page errors (${errors.join("; ")})`, errors.length === 0);
  }
  await browser.close();
  process.exit(fails.length ? 1 : 0);
}
main();
