import { describe, expect, it, vi } from "vitest";
import { colorResolver, hexText, parseColor, rgbaText } from "$lib/color";

describe("parseColor", () => {
  it.each([
    ["#7a2b3a", { r: 122, g: 43, b: 58, a: 1 }],
    ["#FFF", { r: 255, g: 255, b: 255, a: 1 }],
    ["#0008", { r: 0, g: 0, b: 0, a: 136 / 255 }],
    ["#11223380", { r: 17, g: 34, b: 51, a: 128 / 255 }],
    ["rgb(1, 2, 3)", { r: 1, g: 2, b: 3, a: 1 }],
    ["rgba(1, 2, 3, 0.5)", { r: 1, g: 2, b: 3, a: 0.5 }],
    ["rgb(1 2 3 / 25%)", { r: 1, g: 2, b: 3, a: 0.25 }],
    [" rgb(10.6, 0, 0) ", { r: 11, g: 0, b: 0, a: 1 }],
  ])("reads %s", (text, want) => {
    expect(parseColor(text)).toEqual(want);
  });

  it.each(["oklch(0.6 0.1 20)", "color(srgb 0.1 0.2 0.3)", "red", "", "#12", "var(--x)"])("leaves %s to the browser", (text) => {
    expect(parseColor(text)).toBeNull();
  });
});

describe("writing a colour", () => {
  it("multiplies the colour's own alpha", () => {
    expect(rgbaText({ r: 1, g: 2, b: 3, a: 1 }, 0.45)).toBe("rgba(1, 2, 3, 0.45)");
    expect(rgbaText({ r: 1, g: 2, b: 3, a: 0.5 }, 0.5)).toBe("rgba(1, 2, 3, 0.25)");
    expect(rgbaText({ r: 1, g: 2, b: 3, a: 0.5 })).toBe("rgba(1, 2, 3, 0.5)");
  });

  it("writes hex without the alpha", () => {
    expect(hexText({ r: 122, g: 43, b: 58, a: 0.2 })).toBe("#7a2b3a");
    expect(hexText({ r: 0, g: 5, b: 255, a: 1 })).toBe("#0005ff");
  });
});

describe("colorResolver", () => {
  it("takes rgb() straight from the computed value", () => {
    const paint = vi.fn(() => null);
    const resolve = colorResolver({ compute: () => "rgba(100, 103, 95, 0.5)", paint });
    expect(resolve("#64675f80")).toEqual({ r: 100, g: 103, b: 95, a: 0.5 });
    expect(paint).not.toHaveBeenCalled();
  });

  it("paints what the browser computes in another colour space", () => {
    const paint = vi.fn(() => ({ r: 200, g: 90, b: 80, a: 0.6 }));
    const resolve = colorResolver({ compute: () => "oklch(0.6 0.15 30 / 0.6)", paint });
    expect(resolve("color-mix(in oklch, red 60%, transparent)")).toEqual({ r: 200, g: 90, b: 80, a: 0.6 });
    expect(paint).toHaveBeenCalledWith("oklch(0.6 0.15 30 / 0.6)");
  });

  it("asks the browser once per value", () => {
    const compute = vi.fn((v: string) => (v === "a" ? "rgb(1, 1, 1)" : "rgb(2, 2, 2)"));
    const resolve = colorResolver({ compute, paint: () => null });
    expect(resolve("a").r).toBe(1);
    expect(resolve("b").r).toBe(2);
    expect(resolve("a").r).toBe(1);
    expect(compute).toHaveBeenCalledTimes(2);
  });

  it("asks again after forget, as the same text can mean another colour in another theme", () => {
    let text = "rgb(26, 27, 25)";
    const resolve = colorResolver({ compute: () => text, paint: () => null });
    expect(resolve("currentcolor").r).toBe(26);
    text = "rgb(231, 233, 229)";
    expect(resolve("currentcolor").r).toBe(26);
    resolve.forget();
    expect(resolve("currentcolor").r).toBe(231);
  });

  it("gives an opaque colour when the browser can do neither", () => {
    const resolve = colorResolver({ compute: () => "", paint: () => null });
    expect(resolve("nonsense").a).toBe(1);
  });
});
