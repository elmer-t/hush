// Browser check for the theming groundwork (#254): tokens in any CSS colour format reach the
// graph and the diagrams, a token change without a scheme switch recolours both, a plain
// stylesheet added last wins over the app's styles, and no colour in the editor is one of
// CodeMirror's defaults. Needs `npm run dev` (Vite on :1420, or HUSH_DEV_URL) and Playwright:
//   NODE_PATH=$(npm root -g) node scripts/check-theming.cjs [screenshot dir]
// Exits 1 when a check fails. For the before/after comparison see theming-snapshot.cjs.
const { chromium } = require("playwright");
const URL = process.env.HUSH_DEV_URL || process.env.DEV_URL || "http://127.0.0.1:1420/";
const SHOTS = process.argv[2];
const NOTE = "Text with a word and the word again.\n\n```mermaid\nflowchart TD\n  A[Start] --> B[Done]\n```\n";

function mocks() {
  const graph = {
    nodes: [
      { key: "n1", kind: "note", id: 1, label: "Centre note", folder: "", topic: null, tags: [], depth: 0 },
      { key: "n2", kind: "note", id: 2, label: "Linked note", folder: "a", topic: null, tags: [], depth: 1 },
      { key: "n3", kind: "note", id: 3, label: "Other note", folder: "b", topic: null, tags: [], depth: 1 },
    ],
    edges: [
      { source: "n1", target: "n2", kind: "link", score: null },
      { source: "n1", target: "n3", kind: "link", score: null },
      { source: "n2", target: "n3", kind: "link", score: null },
    ],
    total: 3, capped: false, meaningUnavailable: false,
  };
  const model = { model: "m", readyModel: "m", load: { state: "ready" }, reduced: null };
  const summary = (id) => ({ id, folder: "docs", title: id === 1 ? "Alpha" : "Beta", author: null, topic: null, rating: null, readStatus: "unread", createdAt: 1.6e12, updatedAt: 1.7e12 });
  const meta = { author: null, topic: null, rating: null, tags: [], frontmatterTags: [], attributes: [] };
  const replies = {
    vault_status: { name: "work", path: "C:\\vaults\\work.hush", icon: null }, folders: ["docs"], folder_sizes: [{ path: "docs", bytes: 1000 }],
    sidebar_view: "tree", sidebar_search_scope: "folder", sidebar_search_mode: "words", collapsed_sections: [], tag_suggestions: [], related_notes: [], backlinks: [], outgoing_links: [],
    search_facets: { tags: [], authors: [], topics: [], attributes: [] }, recent_opened_notes: [], trash_count: 0, trash_entries: [],
    search_notes: { hits: [], newestFirst: false, cancelled: false }, restore_position: true,
    auto_lock_minutes: 10, default_author: "", trash_days: 30, confirm_trash: true, recent_opened_count: 10,
    index_all_cores: false, memory_security: { on: false, active: false }, graph, graph_scope: null,
    model_downloads: [], tag_list: [], recent_vaults: [], third_party_notices: "", suggestion_threshold: { model: "m", threshold: null, default: 0.8 }, tag_training: [],
    gpu_status: { adapters: [], best: null, enabled: true, model: "m", device: "cpu", reason: null, gpuModel: "m" },
    index_status: { state: "idle" }, model_status: model, model_overview: { status: model, model: "m", notes: 3, defaultRate: 1, models: [] },
    vault_space: { fileBytes: 1e6, reclaimableBytes: 0, trashNotes: 0, trashTextBytes: 0, neededBytes: 1e6, incremental: true, worthCompacting: false },
  };
  localStorage.setItem("hush.graph.display", JSON.stringify({ labelSize: 0 }));
  localStorage.setItem("hush.layout.editorMode", JSON.stringify("source"));
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 0,
    invoke: async (cmd, args) => {
      if (cmd.startsWith("plugin:")) return cmd === "plugin:app|version" ? "0.4.0" : 0;
      if (cmd === "folder_notes") return args.folder === "docs" ? [1, 2].map((id) => ({ ...summary(id), size: 1000 })) : [];
      if (cmd === "open_note") return { note: { ...summary(args.id), body: "Alpha body\n", tags: [] }, meta, position: null };
      return cmd in replies ? structuredClone(replies[cmd]) : null;
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

/** Runs in the page: how many pixels of `selector`'s screenshot (a data URL) are within `tolerance` of each colour. */
async function countPixels(dataUrl, colours, tolerance) {
  const img = new Image();
  img.src = dataUrl;
  await img.decode();
  const canvas = Object.assign(document.createElement("canvas"), { width: img.width, height: img.height });
  const ctx = canvas.getContext("2d");
  ctx.drawImage(img, 0, 0);
  const d = ctx.getImageData(0, 0, img.width, img.height).data;
  const counts = colours.map(() => 0);
  for (let i = 0; i < d.length; i += 4) {
    colours.forEach((c, k) => {
      if (Math.abs(d[i] - c[0]) <= tolerance && Math.abs(d[i + 1] - c[1]) <= tolerance && Math.abs(d[i + 2] - c[2]) <= tolerance) counts[k]++;
    });
  }
  return counts;
}

async function main() {
  const browser = await chromium.launch();
  const fails = [];
  const check = (name, ok, detail = "") => {
    console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : `: ${detail}`}`);
    if (!ok) fails.push(name);
  };
  const errors = [];

  // 1. Graph and diagrams, on the harness that mounts Settings, the Live editor and the graph.
  {
    const ctx = await browser.newContext({ colorScheme: "light", viewport: { width: 1400, height: 900 } });
    const page = await ctx.newPage();
    page.on("pageerror", (e) => errors.push(e.message));
    await page.addInitScript(mocks);
    await page.goto(URL);
    await page.waitForTimeout(800);
    await page.evaluate(() => import("/src/lib/checks/theme-harness.svelte.ts"));
    await page.evaluate(async () => (window.__color = await import("/src/lib/color.ts")));
    await page.evaluate((b) => window.__mountAll(b), NOTE);
    const diagramsDone = () => page.waitForFunction(() => document.querySelector('.mermaid-block[data-state="done"]') && !document.querySelector('.mermaid-block[data-state="pending"]'), null, { timeout: 30000 });
    await diagramsDone();
    await page.waitForTimeout(2500); // the graph layout

    const svgIds = () => page.evaluate(() => [...document.querySelectorAll(".mermaid-block svg")].map((s) => s.id).join());
    const setTokens = async (tokens) => {
      const before = await svgIds();
      await page.evaluate((t) => {
        for (const [name, value] of Object.entries(t)) document.documentElement.style.setProperty(name, value);
        window.__theme.themeChanged();
      }, tokens);
      await page.waitForFunction((b) => [...document.querySelectorAll(".mermaid-block svg")].map((s) => s.id).join() !== b && !document.querySelector('.mermaid-block[data-state="pending"]'), before, { timeout: 30000 });
      await page.waitForTimeout(400);
    };
    const resolved = (name) => page.evaluate((n) => window.__color.tokenColor(n), name);
    const graphPixels = async (colours, tolerance = 10) => {
      // The canvases only: the legend above them shows the tokens too, opaque.
      const clip = await page.locator("#graph canvas.sigma-edges").boundingBox();
      const shot = (await page.screenshot({ clip })).toString("base64");
      return page.evaluate(([u, c, t, fn]) => new Function(`return (${fn})`)()(u, c, t), [`data:image/png;base64,${shot}`, colours, tolerance, countPixels.toString()]);
    };

    // Tokens in formats that are not `#rrggbb`.
    await setTokens({ "--muted": "oklch(0.7 0.25 145)", "--accent": "color-mix(in oklch, red 60%, blue)" });
    const muted = await resolved("--muted");
    const accent = await resolved("--accent");
    const bg = await resolved("--bg");
    check("oklch() resolves to a colour", muted.a === 1 && muted.g > muted.r + 60 && muted.g > muted.b + 60, JSON.stringify(muted));
    check("color-mix() resolves to a colour", accent.a === 1 && accent.r > 100 && accent.b > 40 && accent.g < accent.r, JSON.stringify(accent));
    // A link edge is --muted (now a green) at 45% over the page. The lines are one pixel wide
    // and anti-aliased, so the test is how green the greenest pixel is: no more than where
    // two edges cross (two layers of 45%), far from the opaque colour.
    const clip = await page.locator("#graph canvas.sigma-edges").boundingBox();
    const shot = (await page.screenshot({ clip })).toString("base64");
    const green = await page.evaluate(async (url) => {
      const img = new Image();
      img.src = url;
      await img.decode();
      const canvas = Object.assign(document.createElement("canvas"), { width: img.width, height: img.height });
      const ctx = canvas.getContext("2d");
      ctx.drawImage(img, 0, 0);
      const d = ctx.getImageData(0, 0, img.width, img.height).data;
      let most = 0, pixels = 0;
      for (let i = 0; i < d.length; i += 4) {
        const excess = d[i + 1] - Math.max(d[i], d[i + 2]);
        if (excess > 8) pixels++;
        most = Math.max(most, excess);
      }
      return { most, pixels };
    }, `data:image/png;base64,${shot}`);
    const opaqueExcess = muted.g - Math.max(muted.r, muted.b);
    const one = opaqueExcess * 0.45;
    const two = opaqueExcess * (1 - 0.55 * 0.55);
    check(
      `graph edges keep their alpha with an oklch() token (greenest pixel +${green.most}; one edge is +${Math.round(one)}, two +${Math.round(two)}, opaque +${opaqueExcess})`,
      green.pixels > 50 && green.most > one * 0.5 && green.most <= two + 8,
      JSON.stringify(green),
    );
    const hex = (c) => "#" + [c.r, c.g, c.b].map((n) => n.toString(16).padStart(2, "0")).join("");
    const svgHas = (text) => page.evaluate((t) => [...document.querySelectorAll("#live .mermaid-block svg")].every((s) => s.innerHTML.toLowerCase().includes(t)), text);
    check("diagrams render, no error", (await page.locator(".mermaid-block[data-state=error]").count()) === 0 && (await page.locator(".mermaid-block svg").count()) >= 1);
    check(`diagrams use the color-mix() accent (${hex(accent)})`, await svgHas(hex(accent)));
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/tokens-other-formats.png` });

    // A token changed at runtime, with no scheme switch.
    const scheme = await page.evaluate(() => document.documentElement.dataset.theme);
    await setTokens({ "--text": "#00aa00", "--graph-none": "rgb(255 0 255)" });
    check("no scheme switch happened", (await page.evaluate(() => document.documentElement.dataset.theme)) === scheme);
    check("a changed --text reaches the diagrams", await svgHas("#00aa00"));
    const labels = await page.evaluate(() => {
      const c = document.querySelector("#graph canvas.sigma-labels");
      const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
      let green = 0, other = 0;
      for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 200) d[i + 1] > 140 && d[i] < 60 && d[i + 2] < 60 ? green++ : other++;
      return { green, other };
    });
    check("a changed --text reaches the graph labels", labels.green > 50 && labels.other === 0, JSON.stringify(labels));
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/token-changed.png` });

    // The palette: twelve tokens, any format.
    await page.evaluate(() => {
      for (let i = 1; i <= 12; i++) document.documentElement.style.setProperty(`--graph-${i}`, "hsl(300 100% 50%)");
      window.__theme.themeChanged();
    });
    await page.waitForTimeout(500);
    const [magenta] = await graphPixels([[255, 0, 255]], 6);
    check(`graph nodes take --graph-1 … --graph-12 (${magenta} px)`, magenta > 100);
    await ctx.close();
  }

  // 2. A stylesheet added last, without !important, in the workspace.
  for (const scheme of ["light", "dark"]) {
    const ctx = await browser.newContext({ colorScheme: scheme, viewport: { width: 1400, height: 900 } });
    const page = await ctx.newPage();
    page.on("pageerror", (e) => errors.push(e.message));
    await page.addInitScript(mocks);
    await page.goto(URL);
    await page.locator(".row.folder[title=docs]").waitFor();
    if (!(await page.locator(".row.note").count())) await page.locator(".row.folder[title=docs]").click();
    await page.locator(".row.note", { hasText: "Alpha" }).first().click();
    await page.locator("main .cm-content").waitFor();
    const style = (selector, property) => page.evaluate(([s, p]) => getComputedStyle(document.querySelector(s))[p], [selector, property]);

    if (scheme === "light") {
      const before = { radius: await style('[data-hush="note-row"]', "borderTopLeftRadius"), font: await style(".cm-content", "fontFamily"), bar: await style('[data-hush="top-bar"]', "backgroundColor") };
      await page.addStyleTag({ content: '[data-hush="note-row"] { border-radius: 0 } .cm-content { font-family: serif } header { background-color: rgb(1, 2, 3) } [data-hush="editor"] .cm-editor .cm-line { padding-left: 77px }' });
      check(`a plain rule squares the note rows (was ${before.radius})`, before.radius !== "0px" && (await style('[data-hush="note-row"]', "borderTopLeftRadius")) === "0px");
      check(`a plain rule changes the editor's font (was ${before.font.slice(0, 20)}…)`, (await style(".cm-content", "fontFamily")) === "serif");
      check("an element selector beats a component's scoped rule", (await style('[data-hush="top-bar"]', "backgroundColor")) === "rgb(1, 2, 3)", before.bar);
      check("the documented pattern beats the editor's own rules", (await style(".cm-line", "paddingLeft")) === "77px");
      check("the regions carry their hooks", await page.evaluate(() => ["top-bar", "sidebar", "folder-tree", "note-row", "tabs", "note", "editor", "details", "details-section"].every((h) => document.querySelector(`[data-hush="${h}"]`))));
      check("the editor's hook says which mode", (await page.getAttribute('[data-hush="editor"]', "data-mode")) === "source");
    }

    // 3. The editor: no colour is one of CodeMirror's defaults; the ones seen come from tokens.
    for (const mode of ["source", "live"]) {
      await page.locator('[data-hush="note-header"] [data-hush="tabs"] button', { hasText: mode === "source" ? "Source" : "Live" }).click();
      await page.waitForTimeout(300);
      for (const focused of [true, false]) {
        if (focused) {
          await page.locator("main .cm-content").click();
          await page.keyboard.press("Control+Home");
          await page.keyboard.press("Shift+Control+ArrowRight"); // selects "Alpha": "Alpha" occurs once, so no match marks
        } else {
          await page.locator('[data-hush="top-bar"]').click({ position: { x: 400, y: 10 } });
        }
        await page.waitForTimeout(200);
        const found = await page.evaluate(async () => {
          const { tokenColor, resolveColor } = await import("/src/lib/color.ts");
          const same = (a, b) => a.r === b.r && a.g === b.g && a.b === b.b && Math.abs(a.a - b.a) < 0.01;
          // CodeMirror's defaults for what an editor shows: selection, cursor, caret, active line, outline.
          const defaults = ["#d9d9d9", "#222", "#d7d4f0", "#233", "black", "white", "#ddd", "#cceeff44", "#99eeff33", "#212121", "#888"].map((c) => resolveColor(c));
          const properties = ["color", "backgroundColor", "borderLeftColor", "borderTopColor", "outlineColor", "caretColor"];
          const bad = [];
          for (const el of document.querySelectorAll("main .cm-editor, main .cm-editor *")) {
            const s = getComputedStyle(el);
            for (const p of properties) {
              if (p === "outlineColor" && s.outlineStyle === "none") continue;
              if (p.startsWith("border") && s[p.replace("Color", "Width")] === "0px") continue;
              const value = resolveColor(s[p]);
              if (value.a === 0) continue;
              if (defaults.some((d) => same(d, value))) bad.push(`${el.className.toString().slice(0, 40)} ${p} ${s[p]}`);
            }
          }
          const selection = document.querySelector("main .cm-selectionBackground");
          const cursor = document.querySelector("main .cm-cursor");
          return {
            bad: [...new Set(bad)],
            selection: selection ? same(resolveColor(getComputedStyle(selection).backgroundColor), tokenColor("--text-selection")) : null,
            cursor: cursor ? same(resolveColor(getComputedStyle(cursor).borderLeftColor), tokenColor("--text")) : null,
            outline: getComputedStyle(document.querySelector("main .cm-editor")).outlineStyle,
          };
        });
        const tag = `${scheme}, ${mode}, ${focused ? "focused" : "not focused"}`;
        check(`${tag}: no colour from CodeMirror's defaults`, found.bad.length === 0, found.bad.slice(0, 4).join("; "));
        check(`${tag}: the selection is --text-selection`, found.selection === true, String(found.selection));
        check(`${tag}: the cursor is --text`, found.cursor !== false, String(found.cursor));
        check(`${tag}: no default focus outline`, found.outline === "none", found.outline);
      }
    }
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
