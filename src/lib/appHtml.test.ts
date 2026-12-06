import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Tauri adds a nonce to a directive of the Content-Security-Policy when the page has an
// inline element of that kind, and a nonce turns `'unsafe-inline'` off for the directive.
// One inline <style> in app.html therefore breaks every style the app sets at run time
// (CodeMirror, mermaid, sigma) in the built app, and only there: the dev server shows nothing.
describe("app.html", () => {
  const html = readFileSync(new URL("../app.html", import.meta.url), "utf8");

  it("has no inline style", () => {
    expect(html).not.toMatch(/<style[\s>]/i);
  });

  it("has no inline script", () => {
    expect(html.match(/<script\b(?![^>]*\bsrc=)[^>]*>/gi)).toBeNull();
  });
});
