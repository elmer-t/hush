import { describe, expect, it } from "vitest";
import { isRemote, srcsetIsRemote, stripRemoteCss } from "$lib/remoteContent";

describe("isRemote", () => {
  it.each([
    "https://example.com/p.png",
    "http://example.com/p.png",
    "HTTPS://EXAMPLE.COM/p.png",
    "//example.com/p.png",
    "\\\\example.com\\p.png",
    "/\\example.com/p.png",
    " https://example.com/p.png",
    "ht\ttps://example.com/p.png",
    "ftp://example.com/p.png",
    "file:///C:/Users/me/secret.png",
    "blob:https://example.com/1",
    "javascript:alert(1)",
    "https:example.com",
    "http://[bad",
  ])("%j leaves the app", (url) => {
    expect(isRemote(url)).toBe(true);
  });

  it.each(["p.png", "./img/p.png", "../p.png", "/p.png", "#arrow", "", "?x=1", "data:image/png;base64,AAAA", "DATA:image/svg+xml,<svg/>", "folder/a:b.png"])(
    "%j stays inside",
    (url) => {
      expect(isRemote(url)).toBe(false);
    },
  );
});

describe("srcsetIsRemote", () => {
  it("looks at every candidate", () => {
    expect(srcsetIsRemote("a.png 1x, b.png 2x")).toBe(false);
    expect(srcsetIsRemote("a.png 1x, https://example.com/b.png 2x")).toBe(true);
    expect(srcsetIsRemote("//example.com/a.png")).toBe(true);
    expect(srcsetIsRemote("")).toBe(false);
  });
});

describe("stripRemoteCss", () => {
  it.each([
    [".a{fill:url(https://example.com/p.png)}", '.a{fill:url("")}'],
    ['.a{background:url("https://example.com/p.png") no-repeat}', '.a{background:url("") no-repeat}'],
    [".a{background:url( 'http://example.com/p.png' )}", '.a{background:url("")}'],
    [".a{background:URL(//example.com/p.png)}", '.a{background:url("")}'],
    [".a{background:url(https://example.com/p.png", '.a{background:url("")'],
    ['@import "https://example.com/a.css";.a{color:red}', ".a{color:red}"],
    ["@import url(https://example.com/a.css) screen;.a{color:red}", ".a{color:red}"],
    ["@IMPORT 'local.css';.a{color:red}", ".a{color:red}"],
    ['@font-face{font-family:x;src:url(https://example.com/f.woff2) format("woff2")}', '@font-face{font-family:x;src:url("") format("woff2")}'],
    ['.a{background:image-set("https://example.com/p.png" 1x)}', '.a{background:image-set("" 1x)}'],
    [".a{background:image-set('//example.com/p.png' 1x)}", '.a{background:image-set("" 1x)}'],
  ])("%s", (css, want) => {
    expect(stripRemoteCss(css)).toBe(want);
  });

  it.each([
    ".a{fill:url(#arrow);marker-end:url('#head')}",
    ".a{background:url(data:image/png;base64,AAAA)}",
    '.a{font-family:"IBM Plex Sans","Segoe UI",sans-serif;content:"a: b"}',
    "#hush-mermaid-1 .node rect{fill:#f4e6e6;stroke:#7a2b3a}",
    "",
  ])("leaves %s as it is", (css) => {
    expect(stripRemoteCss(css)).toBe(css);
  });

  it.each([
    [".a{background:\\75rl(https://example.com/p.png)}"],
    [".a{background:u\\72 l(https://example.com/p.png)}"],
    [".a{background:url(\\68ttps://example.com/p.png)}"],
    [".a{background:url(ht\\74 ps:\\2f\\2f example.com/p.png)}"],
    ["@\\69mport 'https://example.com/a.css';"],
    ['.a{background:image-set("\\68ttps://example.com/p.png" 1x)}'],
  ])("sees through the escapes in %s", (css) => {
    const cleaned = stripRemoteCss(css);
    expect(cleaned).not.toContain("example.com");
  });

  it("keeps an escape that hides nothing", () => {
    const css = '.a\\:b{fill:url(#x)}.c::after{content:"\\201C"}';
    expect(stripRemoteCss(css)).toBe(css);
  });
});
