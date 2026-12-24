import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { KEYS } from "$lib/layout";

const LANGUAGES = [{ id: "nl", name: "Dutch" }, { id: "en-US", name: "English (US)" }];
const backend = vi.hoisted(() => ({ spellLanguages: vi.fn(), checkWords: vi.fn(), personalWords: vi.fn(), addPersonalWord: vi.fn(), removePersonalWord: vi.fn() }));
vi.mock("$lib/api", () => ({ api: backend, errorMessage: String }));

const data = new Map<string, string>();

/** A fresh copy of the module, as after a restart; what is stored stays. */
async function start() {
  vi.resetModules();
  const { Spelling } = await import("$lib/spelling.svelte");
  const spelling = new Spelling();
  await spelling.load();
  return spelling;
}

beforeEach(() => {
  data.clear();
  vi.stubGlobal("localStorage", { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v) });
  backend.spellLanguages.mockReset().mockResolvedValue(LANGUAGES);
  backend.checkWords.mockReset().mockResolvedValue([]);
  backend.personalWords.mockReset().mockResolvedValue([]);
});
afterEach(() => vi.unstubAllGlobals());

describe("the spelling choices", () => {
  it("checks every language by default", async () => {
    const spelling = await start();
    expect(spelling.on).toBe(true);
    expect(spelling.active).toEqual(["nl", "en-US"]);
  });

  it("remembers that spelling, or a language, is off", async () => {
    const spelling = await start();
    spelling.setLanguage("nl", false);
    expect((await start()).active).toEqual(["en-US"]);
    spelling.setOn(false);
    expect((await start()).active).toEqual([]);
  });

  it("uses a language that is new", async () => {
    (await start()).setLanguage("nl", false);
    backend.spellLanguages.mockResolvedValue([...LANGUAGES, { id: "de", name: "German" }]);
    expect((await start()).active).toEqual(["en-US", "de"]);
  });

  it("asks with the languages in use, and again after a change", async () => {
    const spelling = await start();
    await spelling.results.request(["goed"]);
    const before = spelling.revision;
    spelling.setLanguage("en-US", false);
    expect(spelling.revision).toBeGreaterThan(before);
    await spelling.results.request(["goed"]);
    expect(backend.checkWords.mock.calls).toEqual([[["goed"], ["nl", "en-US"]], [["goed"], ["nl"]]]);
  });

  it("stores no words", async () => {
    const spelling = await start();
    spelling.setOn(true);
    spelling.setLanguage("nl", false);
    await spelling.results.request(["geheim"]);
    expect([...data.keys()].sort()).toEqual([KEYS.spelling, KEYS.spellingLanguagesOff].sort());
    expect([...data.values()].join()).not.toContain("geheim");
  });

  it("keeps the reason a check failed, until one works", async () => {
    const spelling = await start();
    backend.checkWords.mockRejectedValueOnce("nl.dic is missing");
    await spelling.results.request(["goed"]);
    expect(spelling.error).toBe("nl.dic is missing");
    await spelling.results.request(["goed"]);
    expect(spelling.error).toBe("");
  });

  it("goes without languages when the list fails, and gets it at the next try", async () => {
    backend.spellLanguages.mockRejectedValueOnce("broken");
    const spelling = await start();
    expect([spelling.active, spelling.error]).toEqual([[], "broken"]);
    await spelling.load();
    expect([spelling.active.length, spelling.error]).toEqual([2, ""]);
  });
});

describe("the user's own words", () => {
  it("come from the vault, and are not asked about", async () => {
    backend.personalWords.mockResolvedValue(["Wantij"]);
    expect((await start()).results.isRight("Wantij")).toBe(true);
  });

  it("are right once added, wrong again once removed, and have the note checked", async () => {
    const spelling = await start();
    backend.checkWords.mockResolvedValue(["fuot"]);
    await spelling.results.request(["fuot"]);
    let { revision } = spelling;
    backend.addPersonalWord.mockResolvedValue(["fuot"]);
    await spelling.add("fuot");
    expect([spelling.results.isRight("fuot"), spelling.personal]).toEqual([true, ["fuot"]]);
    expect(spelling.revision).toBeGreaterThan(revision);
    ({ revision } = spelling);
    backend.removePersonalWord.mockResolvedValue([]);
    await spelling.remove("fuot");
    expect([spelling.results.isRight("fuot"), spelling.personal]).toEqual([false, []]);
    expect(spelling.revision).toBeGreaterThan(revision);
  });

  it("leaves out the ignored ones, which only last until the reload on lock", async () => {
    const spelling = await start();
    spelling.ignore("fuot");
    expect([spelling.results.isRight("fuot"), spelling.personal]).toEqual([true, []]);
    backend.addPersonalWord.mockResolvedValue(["Wantij"]);
    await spelling.add("Wantij");
    expect(spelling.results.isRight("fuot")).toBe(true);
    expect((await start()).results.isRight("fuot")).toBeUndefined();
    expect([...data.values()].join()).not.toContain("fuot");
  });
});
