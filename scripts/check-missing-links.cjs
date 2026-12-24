// Browser check for links to missing notes (#322). Needs `npm run dev` (Vite on :1420) and
// Playwright: `bash scripts/browser-check.sh missing-links [screenshot dir]`. Mounts the Live
// editor alone through src/lib/checks/mermaid-harness.svelte.ts with `missing_links` mocked
// by a small set of notes; exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];
const WIKI = "#scroller .cm-live-wikilink";
const MISSING = "cm-live-wikilink-missing";
const body = [
  "# Links",
  "",
  "An existing note [[Ideas]], a missing one [[Nowhere]], one of two [[Twin]] and [a site](https://example.com).",
  "",
  "By heading [[Nowhere#Part]], by alias [[Nowhere|somewhere]] and by folder [[Projects/Ideas]].",
  "",
  "Highlighted: ==see [[Nowhere]] and [[Ideas]]==.",
  "",
  "| Note | State |",
  "|---|---|",
  "| [[Ideas]] | there |",
  "| [[Nowhere]] | not there |",
  "| [[Only in the table]] | not there |",
  "",
  "Last line.",
].join("\n");

async function main() {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1000, height: 800 } });
  const errors = [];
  // The page boot calls other commands, which the mock refuses with "mock".
  page.on("pageerror", (e) => { if (e.message !== "mock") errors.push(e.message); });
  await page.addInitScript(() => {
    // The vault: the titles that have a note. `calls` are the batches the editor asked for.
    window.vault = { notes: new Set(["ideas", "idea", "twin", "projects/ideas"]), calls: [], hold: null };
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 0,
      invoke: async (cmd, args) => {
        if (cmd !== "missing_links") throw new Error("mock");
        window.vault.calls.push(args.targets);
        if (window.vault.hold) await window.vault.hold;
        return args.targets.filter((t) => !window.vault.notes.has(t.toLowerCase()));
      },
    };
  });
  await page.goto(URL);
  await page.waitForTimeout(1500);
  await page.evaluate(() => import("/src/lib/checks/mermaid-harness.svelte.ts"));

  const results = [];
  const check = (name, got, ok) => results.push({ name, got, ok: ok(got) });
  const same = (a) => (b) => JSON.stringify(a) === JSON.stringify(b);
  const calls = () => page.evaluate(() => window.vault.calls);
  const settle = (ms = 500) => page.waitForTimeout(ms);
  /** Each wikilink drawn, in document order: its text, whether it has the missing look, and how it is drawn. */
  const links = () =>
    page.evaluate(
      ([sel, cls]) =>
        [...document.querySelectorAll(sel)].map((el) => {
          const style = getComputedStyle(el);
          return {
            text: el.textContent,
            missing: el.classList.contains(cls),
            table: el.closest(".cm-live-table") !== null,
            marked: el.closest(".cm-live-mark") !== null,
            color: style.color,
            line: style.textDecorationStyle,
          };
        }),
      [WIKI, MISSING],
    );
  const token = (name) =>
    page.evaluate((n) => {
      const probe = document.createElement("span");
      probe.style.color = `var(${n})`;
      document.body.append(probe);
      const colour = getComputedStyle(probe).color;
      probe.remove();
      return colour;
    }, name);
  const mount = async (text) => {
    await page.evaluate(() => (window.vault.calls = []));
    await page.evaluate((b) => (window.h = window.__mountLive(b)), text);
    await page.waitForSelector("#scroller .cm-content");
    await settle();
  };

  // 1. A note without wikilinks asks nothing.
  await mount("# Plain\n\nNo links here, only [a site](https://example.com).\n");
  check("no wikilinks: no lookup", await calls(), same([]));
  await page.evaluate(() => window.h.unmount());

  // 2. Opening a note: one call with the targets in view, each once.
  await mount(body + "\n");
  check("opening: one lookup, each target once", await calls(), same([["Ideas", "Nowhere", "Twin", "Projects/Ideas", "Only in the table"]]));

  for (const theme of ["light", "dark"]) {
    await page.evaluate((t) => (document.documentElement.dataset.theme = t), theme);
    await settle(100);
    const drawn = await links();
    const missing = await token("--link-missing");
    const accent = await token("--accent");
    const text = drawn.filter((l) => !l.table && !l.marked);
    check(
      `${theme}: in the text, only the links without a note have the missing look`,
      text.map((l) => [l.text, l.missing]),
      same([["Ideas", false], ["Nowhere", true], ["Twin", false], ["Nowhere#Part", true], ["somewhere", true], ["Projects/Ideas", false]]),
    );
    check(`${theme}: a missing link is --link-missing`, text.filter((l) => l.missing).map((l) => l.color), (c) => c.length === 3 && c.every((x) => x === missing));
    check(`${theme}: an existing link is --accent`, text.filter((l) => !l.missing).map((l) => l.color), (c) => c.length === 3 && c.every((x) => x === accent));
    check(`${theme}: the two looks differ`, [missing, accent], ([a, b]) => a !== b);
    check(`${theme}: both keep the dotted underline`, drawn.filter((l) => !l.table).map((l) => l.line), (s) => s.length === 8 && s.every((x) => x === "dotted"));
    const table = drawn.filter((l) => l.table);
    // A table's links have a solid underline, as before #322.
    check(`${theme}: in a table too`, table.map((l) => [l.text, l.missing, l.color, l.line]), same([["Ideas", false, accent, "solid"], ["Nowhere", true, missing, "solid"], ["Only in the table", true, missing, "solid"]]));
    const marked = drawn.filter((l) => l.marked);
    const highlightText = await token("--highlight-text");
    check(
      `${theme}: in a highlight a missing link has the highlight's text colour`,
      marked.map((l) => [l.text, l.missing, l.color]),
      same([["Nowhere", true, highlightText], ["Ideas", false, accent]]),
    );
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/missing-links-${theme}.png` });
  }
  await page.evaluate(() => delete document.documentElement.dataset.theme);

  // 3. The external link is untouched.
  check(
    "an external link keeps its solid underline",
    await page.evaluate(() => getComputedStyle(document.querySelector("#scroller .cm-live-link")).textDecorationStyle),
    (s) => s === "solid",
  );

  // 4. Notes change: the link follows without reopening the note, and keeps its look until the answer.
  const before = (await calls()).length;
  await page.evaluate(() => void (window.vault.hold = new Promise((r) => (window.vault.release = r))));
  await page.evaluate(() => {
    window.vault.notes.add("nowhere");
    window.vault.notes.delete("ideas");
    window.h.notesChanged();
  });
  await settle(200);
  check("while the answer is on its way the look stays", (await links()).filter((l) => !l.table && !l.marked).map((l) => l.missing), same([false, true, false, true, true, false]));
  await page.evaluate(() => { window.vault.release(); window.vault.hold = null; });
  await settle(200);
  check("after notes changed: one more lookup, for everything in view", (await calls()).slice(before), same([["Ideas", "Nowhere", "Twin", "Projects/Ideas", "Only in the table"]]));
  check(
    "a created note's link turns usual, a trashed note's link turns missing, tables included",
    (await links()).map((l) => [l.text, l.missing]),
    same([["Ideas", true], ["Nowhere", false], ["Twin", false], ["Nowhere#Part", false], ["somewhere", false], ["Projects/Ideas", false], ["Nowhere", false], ["Ideas", true], ["Ideas", true], ["Nowhere", false], ["Only in the table", true]]),
  );

  // 5. Typing a new link: no lookup per keystroke, none for the half-typed name, one after the pause.
  const typed = (await calls()).length;
  await page.locator("#scroller .cm-line", { hasText: "Last line." }).click();
  await page.keyboard.press("End");
  await page.keyboard.type(" New [[Fresh idea]]", { delay: 20 });
  check("while typing: no lookup", (await calls()).slice(typed), same([]));
  await settle();
  check("cursor still on the link: no lookup", (await calls()).slice(typed), same([]));
  await page.keyboard.type(" and on.", { delay: 20 });
  await settle();
  check("after the pause, once the cursor left the link: one lookup for the new target only", (await calls()).slice(typed), same([["Fresh idea"]]));
  check("the typed link to a missing note has the missing look", (await links()).find((l) => l.text === "Fresh idea"), (l) => l && l.missing);

  // 6. Editing a link: it keeps its look while the cursor is in it, and follows its new name after.
  const edited = (await calls()).length;
  const look = async () => (await links()).filter((l) => !l.table && !l.marked)[0];
  // The first link is `[[Ideas]]`, missing since step 4. With the cursor at its end it becomes `[[Idea]]`, a note that exists.
  await page.keyboard.press("Control+Home");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Home");
  for (let i = 0; i < "An existing note [[Ideas".length; i++) await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Backspace");
  await settle();
  check("a link being renamed keeps its look, and is not looked up", [await look(), (await calls()).slice(edited)], ([l, c]) => l.text === "Idea" && l.missing && c.length === 0);
  await page.keyboard.press("Control+End");
  await settle();
  check("once the cursor left, it has the look of its new name", await look(), (l) => l.text === "Idea" && !l.missing);

  // 7. Scrolling in a long note asks only for what comes into view, and not again on the way back.
  const long = Array.from({ length: 400 }, (_, i) => `Line ${i} links to [[Note ${i}]].`).join("\n\n");
  await mount(long + "\n");
  const first = await calls();
  check("a long note: one lookup on opening, for the links in view only", [first.length, first[0]?.length < 100], same([1, true]));
  await page.evaluate(() => (document.querySelector("#scroller .cm-scroller").scrollTop = 6000));
  await settle();
  const down = await calls();
  check("after scrolling: one more lookup, for new targets only", [down.length, down[1]?.some((t) => first[0].includes(t))], same([2, false]));
  await page.evaluate(() => (document.querySelector("#scroller .cm-scroller").scrollTop = 0));
  await settle();
  // The editor may draw a little more above than it did on opening; nothing is asked twice.
  const asked = (await calls()).flat();
  check("scrolling back: nothing is asked for a second time", [asked.length, new Set(asked).size], ([n, distinct]) => n === distinct);
  console.log("lookups in the long note:", (await calls()).map((c) => c.length));

  for (const r of results) console.log(`${r.ok ? "ok  " : "FAIL"} ${r.name}: ${JSON.stringify(r.got)}`);
  if (errors.length) console.log("page errors:", errors);
  await browser.close();
  process.exit(results.every((r) => r.ok) && !errors.length ? 0 : 1);
}
main();
