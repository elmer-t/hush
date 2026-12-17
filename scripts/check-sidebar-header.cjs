// Browser check for the sidebar header and the note's folder field (#316). Needs `npm run dev`
// (Vite on :1420, or set HUSH_URL) and Playwright:
//   bash scripts/browser-check.sh sidebar-header [screenshot dir]
// Runs the whole app with mocked commands at sidebar widths 200, 280 and 480 px, in the light
// and dark themes; exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = process.env.HUSH_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

const DEEP = "Acta Marine/0 Inbox/Vessels and crew/Long folder name";

function mocks(opts) {
  const note = (id, folder, title) => ({
    id, folder, title, author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.7e12, updatedAt: 1.7e12,
  });
  const all = [note(1, opts.deep, "2026-09-08 Crew change"), note(2, "Archive", "Old plan"), note(3, "", "Plan ideas")];
  const folders = ["Archive", ...opts.deep.split("/").map((_, i, parts) => parts.slice(0, i + 1).join("/"))];
  window.__calls = [];
  const replies = {
    vault_status: { path: "/vaults/test.hush", name: "test" },
    folders,
    folder_sizes: folders.map((path) => ({ path, bytes: 31_000 })),
    folder_notes: [],
    recent_opened_notes: [all[0], all[1]],
    recent_opened_count: 10,
    recent_opened_collapsed: false,
    model_downloads: [],
    sidebar_view: "tree",
    sidebar_folder: "Acta Marine/0 Inbox",
    sidebar_search_scope: "folder",
    sidebar_search_mode: "words",
    last_opened_note: null,
    trash_count: 0,
    collapsed_sections: [],
    search_facets: { tags: [], topics: [], authors: [], attributeKeys: [] },
    index_status: { state: "idle", done: 0, total: 0 },
    model_status: { model: "e5-small", readyModel: "e5-small", load: { state: "ready" }, reduced: null },
  };
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args) => {
      if (cmd.startsWith("plugin:")) return 1;
      window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? null)) });
      if (cmd === "search_notes") {
        const q = args.query;
        const words = q.text.trim().toLowerCase();
        const hits = all
          .filter((n) => q.folder === null || n.folder === q.folder || n.folder.startsWith(`${q.folder}/`))
          .filter((n) => !words || n.title.toLowerCase().includes(words))
          .map((n) => ({ note: n, snippet: null }));
        return { hits, newestFirst: false, cancelled: false, byMeaning: false, top: null, wordsOnly: null };
      }
      if (cmd === "folder_notes") {
        return all.filter((n) => n.folder === args.folder).map((n) => ({ ...n, size: 9_900 }));
      }
      if (cmd === "open_note") {
        const n = all.find((x) => x.id === args.id);
        const meta = { tags: [], topic: null, author: null, rating: null, attributes: [], frontmatterError: null };
        return { note: { ...n, body: "Some text.", tags: [] }, meta };
      }
      return cmd in replies ? structuredClone(replies[cmd]) : [];
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  try {
    localStorage.setItem("hush.layout.leftWidth", String(opts.width));
    localStorage.setItem("hush.theme", JSON.stringify(opts.theme));
    if (opts.fresh) localStorage.removeItem("hush.layout.foldersCollapsed");
  } catch {}
}

/** Boxes and overflow of the header parts, read in the page. */
function header() {
  const box = (sel) => {
    const e = document.querySelector(sel);
    if (!e) return null;
    const r = e.getBoundingClientRect();
    return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width, mid: (r.top + r.bottom) / 2 };
  };
  const tabs = [...document.querySelectorAll(".sidebar .views button")];
  return {
    search: box(".sidebar label.search"),
    filters: box(".sidebar .search-row .filters"),
    row: box(".sidebar .search-row"),
    views: box(".sidebar .views"),
    tabWidths: tabs.map((b) => b.getBoundingClientRect().width),
    clipped: tabs.filter((b) => { const t = b.querySelector("span"); return t.scrollWidth > t.clientWidth + 1; }).map((b) => b.innerText),
    heading: document.querySelector(".sidebar [data-hush=folder-tree] .heading")?.innerText ?? "",
    overflow: (() => { const s = document.querySelector(".sidebar"); return s.scrollWidth - s.clientWidth; })(),
  };
}

/** The note toolbar: the folder field's own width and the room the toolbar has. */
function toolbar() {
  const bar = document.querySelector("[data-hush=note-header] .toolbar");
  const input = bar.querySelector(".folder input");
  // Controls of different heights are centred on the line, so compare their middles.
  const mids = [...bar.children].filter((e) => !e.classList.contains("spacer")).map((e) => { const r = e.getBoundingClientRect(); return (r.top + r.bottom) / 2; });
  return {
    clipped: input.scrollWidth > input.clientWidth + 1,
    inputWidth: input.getBoundingClientRect().width,
    oneLine: Math.max(...mids) - Math.min(...mids) < 2,
    room: bar.clientWidth,
    overflow: bar.scrollWidth - bar.clientWidth,
  };
}

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok) => { console.log(`${ok ? "ok  " : "FAIL"} ${name}`); if (!ok) fails.push(name); };
  const errors = [];

  for (const theme of ["light", "dark"]) {
    for (const width of [200, 280, 480]) {
      const label = `${width} px, ${theme}`;
      const page = await (await browser.newContext({ viewport: { width: 1400, height: 760 }, deviceScaleFactor: 2 })).newPage();
      page.on("pageerror", (e) => errors.push(e.message));
      await page.addInitScript(mocks, { width, theme, deep: DEEP, fresh: true });
      await page.goto(URL);
      await page.waitForSelector(".sidebar input[type=search]");
      await page.waitForTimeout(700);

      const h = await page.evaluate(header);
      check(`${label}: Filters on the search row, right of the box`, Math.abs(h.filters.mid - h.search.mid) < 1 && h.filters.left >= h.search.right);
      check(`${label}: search row ends where the Filters button ends`, Math.abs(h.filters.right - h.row.right) < 1);
      check(`${label}: Tree/Recent/Suggestions as wide as the search row`, Math.abs(h.views.left - h.row.left) < 1 && Math.abs(h.views.right - h.row.right) < 1);
      // At 200 px the three labels need more room than there is: Suggestions gives way.
      const allowed = width < 280 ? ["Suggestions"] : [];
      check(`${label}: view labels clipped: ${JSON.stringify(h.clipped)}`, h.clipped.every((t) => allowed.includes(t)));
      check(`${label}: Folders heading names no folder (${JSON.stringify(h.heading)})`, !h.heading.includes("Inbox"));
      check(`${label}: no horizontal overflow (${h.overflow})`, h.overflow <= 0);

      // Open the note in the deep folder from Recently opened.
      await page.locator(".sidebar .recent .row", { hasText: "Crew change" }).click();
      await page.waitForSelector("[data-hush=note-header] .folder input");
      await page.waitForTimeout(300);
      const wide = await page.evaluate(toolbar);
      // The editor column is 1400 - sidebar - 300 px details; 480 px leaves too little room.
      if (width < 480) check(`${label}, 1400 px window: whole folder path shown`, !wide.clipped);
      check(`${label}, 1400 px window: toolbar on one line`, wide.oneLine && wide.overflow <= 0);
      if (SHOTS) {
        await page.screenshot({ path: `${SHOTS}/header-${width}-${theme}.png`, clip: { x: 0, y: 0, width: Math.min(1400, width + 760), height: 420 } });
      }
      // An editor column with room for the controls but not for the whole path.
      await page.setViewportSize({ width: width + 950, height: 760 });
      await page.waitForTimeout(300);
      const narrow = await page.evaluate(toolbar);
      check(`${label}, ${width + 950} px window: folder path clipped, controls on one line ${JSON.stringify(narrow)}`, narrow.clipped && narrow.oneLine && narrow.overflow <= 0);
      check(`${label}, ${width + 950} px window: folder field uses the room left (${Math.round(narrow.inputWidth)} px)`, narrow.inputWidth >= 200);
      if (SHOTS && width === 280) {
        await page.screenshot({ path: `${SHOTS}/header-${width}-${theme}-narrow-window.png`, clip: { x: 0, y: 0, width: width + 950, height: 420 } });
      }
      // The narrowest editor column: the controls wrap under the folder field, as before #316.
      await page.setViewportSize({ width: width + 720, height: 760 });
      await page.waitForTimeout(300);
      const least = await page.evaluate(toolbar);
      check(`${label}, ${width + 720} px window: nothing overflows, folder field 100 px or more ${JSON.stringify(least)}`, least.overflow <= 0 && least.inputWidth >= 100);
      await page.close();
    }
  }

  // Behaviour, once, at 280 px.
  const page = await (await browser.newContext({ viewport: { width: 1200, height: 760 }, deviceScaleFactor: 2 })).newPage();
  page.on("pageerror", (e) => errors.push(e.message));
  await page.addInitScript(mocks, { width: 280, theme: "light", deep: DEEP, fresh: false });
  await page.goto(URL);
  await page.waitForSelector(".sidebar input[type=search]");
  await page.waitForTimeout(700);
  const box = page.locator(".sidebar input[type=search]");
  const toggle = page.locator(".sidebar [data-hush=folder-tree] .heading .toggle");
  const rows = page.locator(".sidebar [data-hush=folder-tree] .rows");

  check("Folders heading starts expanded", (await toggle.getAttribute("aria-expanded")) === "true" && (await rows.isVisible()));
  await toggle.click();
  check("click folds the tree to its heading", (await toggle.getAttribute("aria-expanded")) === "false" && !(await rows.isVisible()));
  check("folded state stored", (await page.evaluate(() => localStorage.getItem("hush.layout.foldersCollapsed"))) === "true");
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/folders-collapsed.png`, clip: { x: 0, y: 0, width: 600, height: 420 } });
  await page.reload();
  await page.waitForSelector(".sidebar input[type=search]");
  await page.waitForTimeout(700);
  check("still folded after a reload", (await toggle.getAttribute("aria-expanded")) === "false" && !(await rows.isVisible()));
  await page.getByRole("button", { name: "New folder" }).click();
  check("New folder unfolds the tree", (await toggle.getAttribute("aria-expanded")) === "true" && (await rows.isVisible()));
  await page.keyboard.press("Escape");

  await page.locator(".sidebar .row.folder", { hasText: "Archive" }).click();
  check("a folder is selected", (await page.locator(".sidebar .row.folder.selected").count()) === 1);
  const r = await rows.boundingBox();
  await page.mouse.click(r.x + r.width / 2, r.y + r.height - 6);
  await page.waitForTimeout(200);
  check("click below the rows: no folder selected (top level)", (await page.locator(".sidebar .row.folder.selected").count()) === 0);
  check("search placeholder back to the whole vault", (await box.getAttribute("placeholder")) === "Search notes");

  await page.locator(".sidebar .search-row .filters").click();
  check("Filters button opens the filter panel", (await page.locator(".sidebar .search-row .filters").getAttribute("aria-expanded")) === "true");
  await page.locator(".sidebar .search-row .filters").click();

  await page.locator("body").click({ position: { x: 900, y: 600 } });
  await page.keyboard.press("Control+k");
  check("Ctrl K focuses the search box", await box.evaluate((e) => e === document.activeElement));
  await box.fill("plan");
  await page.waitForTimeout(500);
  await page.keyboard.press("Alt+m");
  await page.waitForTimeout(100);
  check("Alt+M switches to Meaning", (await page.locator(".sidebar .mode-switch button", { hasText: "Meaning" }).getAttribute("aria-pressed")) === "true");
  await page.keyboard.press("Alt+m");

  check(`no page errors (${errors.join("; ")})`, errors.length === 0);
  await browser.close();
  if (fails.length) {
    console.log(`\n${fails.length} failed`);
    process.exit(1);
  }
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
