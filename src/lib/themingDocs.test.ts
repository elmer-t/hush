import { describe, expect, it } from "vitest";
// @ts-expect-error type error without @types/node package
import { readdirSync, readFileSync } from "node:fs";

// docs/theming.md is the interface for anyone restyling Hush (#254): every token and every
// `data-hush` hook is in it, and every hook it names exists.

const read = (path: string): string => readFileSync(new URL(path, import.meta.url), "utf8");
const docs = read("../../docs/theming.md");
const css = read("../app.css");
const lib = new URL("./", import.meta.url);
const components = [
  ...(readdirSync(lib) as string[]).filter((f) => f.endsWith(".svelte")).map((f) => read(f)),
  // The root layout holds the full screen hint (#266).
  read("../routes/+layout.svelte"),
];

/** Every custom property declared on `:root` in app.css. */
const tokens = [
  ...new Set(
    [...css.matchAll(/:root[^{]*\{([^}]*)\}/g)].flatMap((rule) => [...rule[1].matchAll(/^\s*(--[a-z0-9-]+)\s*:/gm)].map((m) => m[1])),
  ),
];
const used = new Set(components.flatMap((text) => [...text.matchAll(/data-hush="([a-z-]+)"/g)].map((m) => m[1])));
const documented = new Set([...docs.matchAll(/^\| `([a-z][a-z-]*)` \|/gm)].map((m) => m[1]).filter((name) => name !== "data-hush"));

describe("docs/theming.md", () => {
  it("lists every token of app.css", () => {
    expect(tokens.length).toBeGreaterThan(90);
    // "`--graph-1` … `--graph-12`" covers the ten between.
    const ranged = (t: string) => /^--graph-\d+$/.test(t) && docs.includes("`--graph-1` … `--graph-12`");
    expect(tokens.filter((t) => !docs.includes(`\`${t}\``) && !ranged(t))).toEqual([]);
  });

  it("names no token that does not exist", () => {
    const named = [...new Set([...docs.matchAll(/`(--[a-z0-9-]+)`/g)].map((m) => m[1]))];
    expect(named.filter((t) => !tokens.includes(t))).toEqual([]);
  });

  it("lists every hook in the components, and only those", () => {
    expect(used.size).toBeGreaterThanOrEqual(20);
    expect([...used].sort()).toEqual([...documented].sort());
  });

  it("has the parts #254 names", () => {
    for (const hook of ["top-bar", "sidebar", "folder-tree", "note-list", "note-row", "tabs", "editor", "details", "details-section", "activity", "graph", "settings", "settings-section", "unlock", "dialog", "context-menu", "find-bar", "link-bar"]) {
      expect(used, hook).toContain(hook);
    }
  });
});

describe("the layers", () => {
  it("are declared before anything else in app.css, app first", () => {
    const first = css.replace(/\/\*[\s\S]*?\*\//g, "").trim().split("\n")[0];
    expect(first).toBe("@layer app, components;");
  });

  it("are declared in a stylesheet that app.html links before any other: the build drops the line from app.css", () => {
    const html = read("../app.html");
    const link = html.indexOf('href="%sveltekit.assets%/layers.css"');
    expect(link).toBeGreaterThan(0);
    expect(link).toBeLessThan(html.indexOf("%sveltekit.head%"));
    expect(read("../../static/layers.css").replace(/\/\*[\s\S]*?\*\//g, "").trim()).toBe("@layer app, components;");
  });

  it("are not declared in an inline <style>: Tauri would add a nonce to style-src, which switches 'unsafe-inline' off", () => {
    expect(read("../app.html").replace(/<!--[\s\S]*?-->/g, "")).not.toMatch(/<style/);
  });

  it("hold every rule of app.css", () => {
    const body = css.replace(/\/\*[\s\S]*?\*\//g, "");
    const before = body.slice(0, body.indexOf("@layer app {"));
    expect(before.replace(/@layer app, components;|@import "[^"]+";/g, "").trim()).toBe("");
    expect(body.trim().endsWith("}")).toBe(true);
  });
});
