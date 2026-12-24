// Browser check for spelling (#319): in Source and Live only the misspelled words have the
// wavy line, in both themes; not the word being typed; the lines follow edits; a late answer
// draws nothing in the wrong place; a failing backend leaves the editor alone; the choices in
// Settings work at once and after a restart; the menu on a misspelled word (#320); the webview's own checker is off everywhere.
// Also measures a keystroke in a 5,000-line note with checking on and off.
// Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   bash scripts/browser-check.sh spelling [screenshot dir]
// Mounts the editor through src/lib/checks/spelling-harness.svelte.ts with a mocked backend
// that knows a few words, and exits 1 when a check fails.
const { chromium } = require("playwright");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];

const DOC = [
  "---", "title: frontmattr", "---", "",
  "# Een kop met een fuot", "",
  "Dit is de auto's zee-egel en 's avonds a mistaek in the text.", "",
  "Skip `cdoe` and [a lnik](https://exmaple.com/pgae), [[Targte|alais]] and #tga.", "",
  "```js", "const cdoe = 1;", "```", "",
].join("\n");
const EXPECTED = ["fuot", "mistaek", "lnik", "alais"];

function mocks() {
  const DUTCH = "een kop met dit is de auto's zee-egel en avonds in tekst woord".split(" ");
  const ENGLISH = "is in the text skip and title met mistake".split(" ");
  const settings = {
    theme_state: { folder: "", themes: [], chosen: null, safeMode: false }, auto_lock_minutes: 10, default_author: "", trash_days: 30,
    confirm_trash: true, recent_opened_count: 10, restore_position: true, tag_list: [], tag_training: [], folders: [], model_downloads: [],
    "plugin:app|version": "0", suggestion_threshold: { model: "", threshold: null, default: 0.8 },
  };
  window.backend = { calls: [], delay: 0, fail: false, suggestDelay: 0, own: [] };
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args) => {
      if (cmd === "spell_languages") return [{ id: "nl", name: "Dutch" }, { id: "en-US", name: "English (US)" }];
      if (cmd === "check_words") {
        window.backend.calls.push(structuredClone(args));
        await new Promise((r) => setTimeout(r, window.backend.delay));
        if (window.backend.fail) throw { kind: "spelling", message: "broken" };
        const known = [...(args.languages.includes("nl") ? DUTCH : []), ...(args.languages.includes("en-US") ? ENGLISH : [])];
        return args.words.filter((w) => !known.includes(w.toLowerCase()));
      }
      if (cmd === "suggest_words") {
        await new Promise((r) => setTimeout(r, window.backend.suggestDelay));
        return { mistaek: ["mistake", "mistakes"], fuot: ["fout", "foto", "voet"] }[args.word] ?? [];
      }
      if (cmd === "personal_words") return [...window.backend.own];
      if (cmd === "add_personal_word") return (window.backend.own.push(args.word), [...window.backend.own]);
      if (cmd === "remove_personal_word") return (window.backend.own = window.backend.own.filter((w) => w !== args.word));
      if (cmd.startsWith("plugin:event|")) return 1;
      if (cmd in settings) return structuredClone(settings[cmd]);
      // The app's own start, behind the harness, asks for more; that is not what is checked.
      throw Object.assign(new Error(`not mocked: ${cmd}`), { kind: "mock" });
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

const underlined = (page) => page.evaluate(() => {
  // One word can be drawn in pieces; pieces that touch are one.
  const words = [];
  let last = null;
  for (const el of document.querySelectorAll(".cm-misspelled")) {
    if (last && last.nextSibling === el) words[words.length - 1] += el.textContent;
    else words.push(el.textContent);
    last = el;
  }
  return words;
});
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

async function open(browser, scheme, storage) {
  const context = await browser.newContext({ colorScheme: scheme, viewport: { width: 860, height: 1000 }, deviceScaleFactor: SHOTS ? 2 : 1, storageState: storage });
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", (e) => e.message.startsWith("not mocked:") || page.errors.push(String(e)));
  await page.addInitScript(mocks);
  await page.goto(URL);
  await page.waitForTimeout(1500);
  await page.evaluate(() => import("/src/lib/checks/spelling-harness.svelte.ts"));
  page.errors.length = 0;
  return page;
}
const mount = async (page, doc, mode) => {
  await page.evaluate(([d, m]) => void (window.h = window.__mountSpelling(d, m)), [doc, mode]);
  await page.waitForSelector(".cm-content");
  await page.waitForTimeout(400);
};

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok, detail) => {
    console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok || detail === undefined ? "" : `  (${JSON.stringify(detail)})`}`);
    if (!ok) fails.push(name);
  };

  async function editor(scheme, mode) {
    const tag = `${scheme} ${mode}`;
    const page = await open(browser, scheme);
    await mount(page, DOC, mode);
    let words = await underlined(page);
    // Not "a" (one letter), nor anything in the frontmatter, code, targets and tags.
    check(`${tag}: only the misspelled words are underlined`, same(words, EXPECTED), words);
    const asked = await page.evaluate(() => window.backend.calls.flatMap((c) => c.words));
    check(`${tag}: words are sent, each once, and no skipped text`, new Set(asked).size === asked.length && !asked.some((w) => /\s|frontmattr|cdoe|exmaple|Targte|tga/.test(w)), asked);
    const style = await page.evaluate(() => {
      const s = getComputedStyle(document.querySelector(".cm-misspelled"));
      const probe = document.body.appendChild(document.createElement("i"));
      probe.style.color = "var(--misspelled)";
      const token = getComputedStyle(probe).color;
      probe.remove();
      return [s.textDecorationStyle, s.textDecorationColor === token];
    });
    check(`${tag}: the line is wavy, in the token's colour`, same(style, ["wavy", true]), style);

    // The lines move with an edit above them, before any check runs.
    const moved = await page.evaluate(() => {
      const at = window.h.view.state.doc.toString().indexOf("Een kop");
      window.h.insert(at, at, "woord ");
      return [...document.querySelectorAll(".cm-misspelled")].map((el) => el.textContent);
    });
    check(`${tag}: an edit above does not shift the lines`, same(moved, EXPECTED), moved);

    // Correcting a word takes its line away at once.
    const fixed = await page.evaluate(() => {
      const at = window.h.view.state.doc.toString().indexOf("mistaek");
      window.h.insert(at, at + 7, "mistake");
      return document.querySelectorAll(".cm-misspelled").length;
    });
    await page.waitForTimeout(450);
    words = await underlined(page);
    check(`${tag}: correcting a word removes its line`, fixed === 3 && same(words, ["fuot", "lnik", "alais"]), [fixed, words]);
    const at = await page.evaluate(() => {
      const from = window.h.view.state.doc.toString().indexOf("fuot");
      return [window.h.at(from + 2), from, window.h.at(from - 3)];
    });
    check(`${tag}: the misspelled word at a position is found`, at[0]?.word === "fuot" && at[0].from === at[1] && at[2] === null, at);

    // The word being typed.
    await page.evaluate(() => window.h.cursor(window.h.view.state.doc.length));
    await page.keyboard.type("wrod");
    await page.waitForTimeout(500);
    words = await underlined(page);
    check(`${tag}: the word being typed has no line`, !words.includes("wrod"), words);
    await page.keyboard.type(" ");
    await page.waitForTimeout(500);
    words = await underlined(page);
    check(`${tag}: it has one after the cursor left it`, words.includes("wrod"), words);

    // The answer comes when the text is another.
    await page.evaluate(() => {
      window.backend.delay = 500;
      window.h.insert(window.h.view.state.doc.length, window.h.view.state.doc.length, "\n\nnieuwfuot de tekst");
    });
    await page.waitForTimeout(450);
    await page.evaluate(() => {
      const at = window.h.view.state.doc.toString().indexOf("nieuwfuot");
      window.h.insert(at, at + 9, "woord");
    });
    let stray = false;
    for (let i = 0; i < 12; i++) {
      await page.waitForTimeout(80);
      words = await underlined(page);
      stray ||= !same(words, ["fuot", "lnik", "alais", "wrod"]);
    }
    check(`${tag}: a late answer underlines nothing else`, !stray, words);
    await page.evaluate(() => (window.backend.delay = 0));

    // With a find match and the selection on top.
    await page.evaluate(() => window.h.find("fuot"));
    await page.waitForTimeout(150);
    const match = await page.evaluate(() => {
      const el = document.querySelector(".cm-searchMatch-selected .cm-misspelled");
      return el && [getComputedStyle(el).textDecorationStyle, getComputedStyle(el).textDecorationColor, getComputedStyle(el).color];
    });
    check(`${tag}: a find match keeps the line, in the match's text colour`, !!match && match[0] === "wavy" && match[1] === match[2], match);
    if (SHOTS) await page.locator("#editor").screenshot({ path: `${SHOTS}/spelling-${scheme}-${mode}-find.png` });
    await page.evaluate(() => window.h.find(""));
    if (SHOTS) {
      await page.click(".cm-content");
      await page.keyboard.press("Control+a");
      await page.waitForTimeout(150);
      await page.locator("#editor").screenshot({ path: `${SHOTS}/spelling-${scheme}-${mode}-selected.png` });
    }

    // A failing backend: no lines, and the editor works.
    await page.evaluate(() => {
      window.backend.fail = true;
      window.h.recheck();
      window.h.cursor(window.h.view.state.doc.length);
    });
    await page.keyboard.type("nog wat ");
    await page.waitForTimeout(500);
    const text = await page.evaluate(() => window.h.view.state.doc.toString());
    words = await underlined(page);
    check(`${tag}: a failing backend leaves the editor working, without lines`, text.endsWith("nog wat ") && words.length === 0, words);
    check(`${tag}: no page errors`, page.errors.length === 0, page.errors);
    await page.close();
  }

  async function settings() {
    const page = await open(browser, "light");
    await mount(page, DOC, "live");
    const card = page.locator("[data-spelling]");
    const box = (name) => card.getByLabel(name, { exact: true });
    check("settings: spelling and both languages are on", (await box("Check spelling").isChecked()) && (await box("Dutch").isChecked()) && (await box("English (US)").isChecked()));
    if (SHOTS) await card.screenshot({ path: `${SHOTS}/spelling-settings.png` });

    await box("English (US)").uncheck();
    await page.waitForTimeout(300);
    let words = await underlined(page);
    check("settings: without English, English words are underlined in the open note", words.includes("the") && words.includes("mistaek") && !words.includes("kop"), words);

    await box("Dutch").uncheck();
    await page.waitForTimeout(300);
    const before = await page.evaluate(() => window.backend.calls.length);
    check("settings: without a language there are no lines", (await underlined(page)).length === 0);
    await box("English (US)").check();
    await box("Check spelling").uncheck();
    await page.waitForTimeout(300);
    check("settings: off takes the lines away and disables the languages", (await underlined(page)).length === 0 && (await box("Dutch").isDisabled()));
    await page.evaluate(() => (window.backend.calls.length = 0, window.h.cursor(window.h.view.state.doc.length)));
    await page.keyboard.type("nog een wrod ");
    await page.waitForTimeout(500);
    check("settings: off sends no words", (await page.evaluate(() => window.backend.calls.length)) === 0, before);

    // Another page with the same storage: a restart.
    const again = await open(browser, "light", await page.context().storageState());
    await mount(again, DOC, "source");
    const later = again.locator("[data-spelling]");
    check("settings: remembered after a restart",
      !(await later.getByLabel("Check spelling").isChecked()) && !(await later.getByLabel("Dutch").isChecked()) && (await later.getByLabel("English (US)").isChecked())
      && (await underlined(again)).length === 0 && (await again.evaluate(() => window.backend.calls.length)) === 0);

    const fields = await page.evaluate(() => {
      const all = [...document.querySelectorAll("input, textarea, [contenteditable]")];
      return [all.length, all.filter((el) => el.spellcheck).length];
    });
    check("the webview's own checker is off in every field", fields[0] > 5 && fields[1] === 0, fields);
    check("settings: no page errors", page.errors.length + again.errors.length === 0, [...page.errors, ...again.errors]);
    await page.close();
    await again.close();
  }

  async function menu(mode) {
    const tag = `menu, ${mode}`;
    const page = await open(browser, "light");
    await mount(page, DOC, mode);
    const text = () => page.evaluate(() => window.h.view.state.doc.toString());
    const word = (w) => page.locator(".cm-misspelled", { hasText: w });
    const box = page.getByRole("menu");
    const item = (name) => box.getByRole("menuitem", { name, exact: true });
    const focused = () => page.evaluate(() => document.activeElement?.closest(".cm-content") ? "editor" : document.activeElement?.textContent.trim());

    await word("mistaek").click({ button: "right" });
    await item("mistake").waitFor();
    const labels = (await box.getByRole("menuitem").allTextContents()).map((t) => t.trim());
    check(`${tag}: suggestions, then add and ignore`, same(labels, ["mistake", "mistakes", "Add to dictionary", "Ignore until locked"]), labels);
    check(`${tag}: the first suggestion has the focus`, (await focused()) === "mistake", await focused());
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/spelling-menu-${mode}.png` });
    await item("mistake").click();
    const corrected = await text();
    check(`${tag}: a suggestion replaces the word`, corrected === DOC.replace("mistaek", "mistake") && (await focused()) === "editor", corrected);
    await page.keyboard.type("n");
    await page.keyboard.press("Control+z");
    check(`${tag}: typing after it is a step of its own`, (await text()) === corrected, await text());
    await page.keyboard.press("Control+z");
    check(`${tag}: one undo brings the word back`, (await text()) === DOC, await text());
    await page.waitForTimeout(450);

    // While the suggestions are looked up, nothing that is there moves when they arrive.
    await page.evaluate(() => (window.backend.suggestDelay = 400));
    await word("fuot").click({ button: "right" });
    const looking = await box.textContent();
    const before = await item("Add to dictionary").boundingBox();
    await item("fout").waitFor();
    const after = await item("Add to dictionary").boundingBox();
    check(`${tag}: opens before the suggestions, and an item never moves down`, looking.includes("Looking for suggestions") && after.y <= before.y, [looking, before, after]);
    await page.keyboard.press("Escape");
    check(`${tag}: Escape closes it and returns the focus`, (await box.count()) === 0 && (await focused()) === "editor", await focused());

    // An answer for a menu that was closed, while another word's is open.
    await word("mistaek").click({ button: "right" });
    await page.keyboard.press("Escape");
    await page.evaluate(() => (window.backend.suggestDelay = 1200));
    await word("lnik").click({ button: "right" });
    await page.waitForTimeout(700);
    check(`${tag}: a late answer for another word is dropped`, (await item("mistake").count()) === 0 && (await box.textContent()).includes("Looking"));
    await box.getByText("No suggestions").waitFor();
    await page.keyboard.press("Escape");
    await page.evaluate(() => (window.backend.suggestDelay = 0));

    // Keyboard only.
    for (const key of ["Shift+F10", "ContextMenu"]) {
      await page.evaluate(() => window.h.cursor(window.h.view.state.doc.toString().indexOf("fuot") + 1));
      await page.keyboard.press(key);
      await item("fout").waitFor();
      await page.keyboard.press("ArrowDown");
      check(`${tag}: ${key} opens it at the cursor, arrows move`, (await focused()) === "foto", await focused());
      await page.keyboard.press("Escape");
    }

    await page.evaluate(() => (window.backend.suggestDelay = 1000));
    await word("fuot").click({ button: "right" });
    await page.keyboard.press("ArrowUp");
    check(`${tag}: ArrowUp during the lookup goes to the last item`, (await focused()) === "Ignore until locked", await focused());
    await page.evaluate(() => window.h.insert(window.h.view.state.doc.length, window.h.view.state.doc.length, " "));
    await page.waitForTimeout(50);
    check(`${tag}: closes when the text changes`, (await box.count()) === 0);
    await page.evaluate(() => (window.backend.suggestDelay = 0));

    // The webview's own menu everywhere else.
    await page.evaluate(() => {
      window.prevented = [];
      window.addEventListener("contextmenu", (e) => window.prevented.push(e.defaultPrevented));
    });
    await page.evaluate(() => {
      const at = window.h.view.coordsAtPos(window.h.view.state.doc.toString().indexOf("avonds") + 2);
      const target = document.elementFromPoint(at.left, at.top + 4);
      target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: at.left, clientY: at.top + 4 }));
      const empty = document.querySelector(".cm-content").getBoundingClientRect();
      document.querySelector(".cm-content").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: empty.right - 4, clientY: empty.bottom - 4 }));
    });
    check(`${tag}: a correct word and empty space keep the usual menu`, same(await page.evaluate(() => window.prevented), [false, false]) && (await box.count()) === 0);

    // Own words and ignored words.
    await word("fuot").click({ button: "right" });
    await item("Ignore until locked").click();
    await page.waitForTimeout(200);
    let words = await underlined(page);
    check(`${tag}: an ignored word loses its line`, same(words, ["mistaek", "lnik", "alais"]), words);
    await word("lnik").click({ button: "right" });
    await item("Add to dictionary").click();
    await page.waitForTimeout(200);
    words = await underlined(page);
    check(`${tag}: an added word loses its line`, same(words, ["mistaek", "alais"]) && same(await page.evaluate(() => window.backend.own), ["lnik"]), words);
    if (SHOTS) await page.locator("[data-spelling]").screenshot({ path: `${SHOTS}/spelling-own-words.png` });
    await page.getByRole("button", { name: "Remove lnik" }).click();
    await page.waitForTimeout(200);
    words = await underlined(page);
    check(`${tag}: removing it in Settings brings the line back`, same(words, ["mistaek", "lnik", "alais"]), words);
    check(`${tag}: no page errors`, page.errors.length === 0, page.errors);
    await page.close();
  }

  async function speed() {
    const page = await open(browser, "light");
    const lines = Array.from({ length: 5000 }, (_, i) => (i % 10 === 0 ? `## Kop ${i}` : i % 2 ? "" : "Dit is de **tekst** met een fuot en `code` in [[Doel|the text]]. ".repeat(4)));
    const run = async (on) => {
      await mount(page, lines.join("\n"), "live");
      await page.locator("[data-spelling]").getByLabel("Check spelling").setChecked(on);
      await page.evaluate(() => {
        const at = window.h.view.state.doc.line(2503).from;
        window.h.view.dispatch({ selection: { anchor: at }, scrollIntoView: true });
      });
      await page.waitForTimeout(600);
      return page.evaluate(() => window.h.type(100));
    };
    const show = (r) => `median ${r.median.toFixed(2)} ms, p95 ${r.p95.toFixed(2)} ms`;
    // Twice, the other way round the second time: the first runs warm the page up.
    for (const order of [[false, true], [true, false]]) {
      const result = {};
      for (const on of order) result[on] = await run(on);
      console.log(`     a keystroke in 5,000 lines: checking off ${show(result.false)}; on ${show(result.true)}`);
      if (order[0]) check("a keystroke with checking on takes less than a frame", result.true.median < 16, result);
    }
    await page.close();
  }

  await Promise.all(["light", "dark"].flatMap((s) => ["source", "live"].map((m) => editor(s, m))));
  await Promise.all([settings(), menu("source"), menu("live")]);
  // Alone: the other pages would disturb the timing.
  await speed();
  await browser.close();
  console.log(fails.length ? `\n${fails.length} failed` : "\nall passed");
  process.exit(fails.length ? 1 : 0);
}

main().catch((e) => { console.error(e); process.exit(1); });
