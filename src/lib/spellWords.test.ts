import { describe, expect, it } from "vitest";
import { EditorState, type Extension } from "@codemirror/state";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { codeLanguage } from "$lib/codeHighlight";
import { liveLanguage } from "$lib/livePreview";
import { findWords, isOwnWord, misspelled, SpellResults, wordRangeAt } from "$lib/spellWords";
import { parsed } from "$lib/testing/parsed";

const MODES: [string, () => Extension][] = [
  ["Source", () => markdown({ base: markdownLanguage, codeLanguages: codeLanguage })],
  ["Live", liveLanguage],
];

describe.each(MODES)("findWords in %s", (_, language) => {
  const state = (doc: string) => parsed(EditorState.create({ doc, extensions: [language()] }));
  const found = (doc: string) => {
    const s = state(doc);
    const words = findWords(s, [{ from: 0, to: s.doc.length }]);
    // Every place is that of its word.
    for (const w of words) expect(s.sliceDoc(w.from, w.to).replaceAll("’", "'").normalize("NFC")).toBe(w.word);
    return words.map((w) => w.word);
  };

  it.each([
    ["prose, headings, lists and quotes", "# Een kop\n\nGewone tekst.\n\n- punt\n\n> citaat", ["Een", "kop", "Gewone", "tekst", "punt", "citaat"]],
    ["text inside formatting", "**vet** _schuin_ ~~weg~~ ==geel==", ["vet", "schuin", "weg", "geel"]],
    ["table cells", "| kop | twee |\n|---|---|\n| cel | vier |", ["kop", "twee", "cel", "vier"]],
    ["apostrophes inside a word", "auto's en foto’s", ["auto's", "en", "foto's"]],
    ["a hyphenated word as one", "een zee-egel", ["een", "zee-egel"]],
    ["no apostrophe or letter of 's avonds", "'s avonds ’s morgens en 't huis", ["avonds", "morgens", "en", "huis"]],
    ["'s-Gravenhage with its apostrophe", "in ’s-Gravenhage", ["in", "'s-Gravenhage"]],
    ["words without the quotes around them", "'woord' “zin”", ["woord", "zin"]],
    ["the words around a slash or a single =", "en/of naam=waarde", ["en", "of", "naam", "waarde"]],
    ["the words around a full stop at the end", "Eerste zin. Tweede zin.", ["Eerste", "zin", "Tweede", "zin"]],
    ["accents, composed", "ge\u0301e\u0301n café", ["géén", "café"]],
    ["the shown text of a link, not its target", '[getoond](https://doel.nl/pad "titel")', ["getoond"]],
    ["the alias of a wikilink, not its target", "zie [[Doelnoot#kop|deze tekst]] nu", ["zie", "deze", "tekst", "nu"]],
  ])("finds %s", (_name, doc, words) => expect(found(doc)).toEqual(words));

  it.each([
    ["frontmatter", "---\ntitle: fuot\ntags: [wrok]\n---\ngoed"],
    ["inline code", "goed `fuot`"],
    ["a fence, its language and its code", "goed\n\n```js\nconst fuot = wrok;\n```"],
    ["an open fence", "goed\n\n```\nfuot"],
    ["indented code", "goed\n\n    fuot"],
    ["a bare URL", "goed https://fuot.nl/wrok"],
    ["an autolink", "goed <https://fuot.nl/wrok>"],
    ["a URL of another kind", "goed obsidian://fuot/wrok"],
    ["a mail address", "goed fuot@wrok.nl"],
    ["a wikilink without an alias", "goed [[Fuot wrok]]"],
    ["an embed", "goed ![[Fuot wrok]]"],
    ["a link reference", "goed\n\n[fuot]: https://wrok.nl"],
    ["HTML tags", 'goed <span class="fuot">'],
    ["an HTML block", '<div class="fuot">\nwrok\n</div>\n\ngoed'],
    ["an HTML comment", "goed <!-- fuot -->"],
    ["entities", "goed &nbsp;"],
    ["#tags", "goed #fuot #wrok/fuot (#fuot) #fuot,#wrok;#fuot"],
    ["domains, paths and file names", "goed fuot.nl src/wrok/fuot.ts C:\\fuot\\wrok.txt"],
    ["a callout's type", "> [!fuot]\n> goed"],
    ["words with digits", "goed mp3fuot fuot2 covid-19"],
    ["words with an underscore", "goed fuot_wrok"],
    ["the pieces of a word with markup in it", "goed **fu**ot"],
    ["single letters", "goed a b x"],
  ])("skips %s", (_name, doc) => expect(found(doc)).toEqual(["goed"]));

  it("finds only the words of the ranges, whole, and none twice", () => {
    const s = state("eerste tweede derde vierde");
    expect(findWords(s, [{ from: 9, to: 11 }, { from: 11, to: 16 }]).map((w) => w.word)).toEqual(["tweede", "derde"]);
  });

  it("stays quick on one long string without spaces", () => {
    const s = state(`goed ${"abc.".repeat(10_000)}`);
    const start = performance.now();
    findWords(s, [{ from: 0, to: s.doc.length }]);
    expect(performance.now() - start).toBeLessThan(1000);
  });

  it.each(["a", "a/", "a-", "a_", "#a", "ab=", "é."])("stays quick on a long run of %j", (piece) => {
    const s = state(`goed ${piece.repeat(20_000)}`);
    const start = performance.now();
    findWords(s, [{ from: 0, to: s.doc.length }]);
    expect(performance.now() - start).toBeLessThan(1000);
  });
});

describe("misspelled", () => {
  const RIGHT = new Set(["enz.", "zee", "egel", "goed", "auto's", "'s-Gravenhage"]);
  const check = (doc: string, isRight = (w: string): boolean | undefined => RIGHT.has(w)) => {
    const s = parsed(EditorState.create({ doc, extensions: [liveLanguage()] }));
    return misspelled(findWords(s, [{ from: 0, to: doc.length }]), isRight);
  };
  const wrong = (doc: string) => check(doc).wrong.map((w) => [w.word, w.from]);

  it("names the wrong words with their places", () => expect(wrong("goed fuot")).toEqual([["fuot", 5]]));
  it("accepts an abbreviation only with its full stop", () => {
    expect(wrong("enz. goed")).toEqual([]);
    expect(wrong("enz goed")).toEqual([["enz", 0]]);
  });
  it("accepts a hyphenated word whose parts are right", () => expect(wrong("zee-egel")).toEqual([]));
  it("names only the wrong part of a hyphenated word", () => expect(wrong("zee-egul")).toEqual([["egul", 4]]));
  it("judges the parts of a word with loose accents too", () => {
    const isRight = (w: string) => ["zé", "egel"].includes(w);
    expect(check("ze\u0301-egel", isRight).wrong).toEqual([]);
    expect(check("ze\u0301-egul", isRight).wrong).toEqual([{ from: 0, to: 8, word: "zé-egul", dot: false }]);
  });
  it("accepts the Dutch forms with an apostrophe", () => expect(wrong("auto’s ’s-Gravenhage")).toEqual([]));

  it("names no word before the answer, and asks once per word, parts included", () => {
    expect(check("fuot fuot zee-egel", () => undefined)).toEqual({ wrong: [], unknown: ["fuot", "zee-egel", "zee", "egel"] });
  });
});

describe("wordRangeAt", () => {
  const state = EditorState.create({ doc: "een auto's, twee" });
  it("is the word touching the position", () => {
    expect(wordRangeAt(state, 6)).toEqual({ from: 4, to: 10 });
    expect(wordRangeAt(state, 10)).toEqual({ from: 4, to: 10 });
  });
  it("is null between words", () => expect(wordRangeAt(state, 11)).toBeNull());
});

describe("isOwnWord", () => {
  const own = new Set(["havenkantoor", "ijsclubhuis", "Wantij", "McFuot"]);
  it.each(["havenkantoor", "Havenkantoor", "HAVENKANTOOR", "IJsclubhuis", "Ijsclubhuis", "Wantij", "WANTIJ", "McFuot"])(
    "accepts %s", (word) => expect(isOwnWord(own, word)).toBe(true));
  it.each(["havenKantoor", "wantij", "wanTIJ", "mcfuot", "Mcfuot", "haven", ""])(
    "does not accept %s", (word) => expect(isOwnWord(own, word)).toBe(false));
});

describe("SpellResults", () => {
  it("asks about each word once, also while the first answer is under way", async () => {
    const asked: string[][] = [];
    const results = new SpellResults(async (words) => (asked.push(words), words.filter((w) => w === "fuot")));
    await Promise.all([results.request(["goed", "fuot"]), results.request(["fuot", "ook"])]);
    await results.request(["goed", "ook"]);
    expect(asked).toEqual([["goed", "fuot"], ["ook"]]);
    expect([results.isRight("goed"), results.isRight("fuot"), results.isRight("nooit")]).toEqual([true, false, undefined]);
  });

  it("leaves the words unknown after a failure, and asks again", async () => {
    let fail = true;
    const results = new SpellResults(async () => {
      if (fail) throw new Error("no dictionary");
      return [];
    });
    await results.request(["goed"]);
    expect(results.isRight("goed")).toBeUndefined();
    fail = false;
    await results.request(["goed"]);
    expect(results.isRight("goed")).toBe(true);
  });

  it("takes own words as right, before what the dictionaries say", async () => {
    const own = new Set<string>();
    const results = new SpellResults(async (words) => words, (w) => own.has(w));
    await results.request(["fuot"]);
    expect(results.isRight("fuot")).toBe(false);
    own.add("fuot");
    expect(results.isRight("fuot")).toBe(true);
    own.delete("fuot");
    expect(results.isRight("fuot")).toBe(false);
  });

  it("drops an answer that arrives after clear", async () => {
    let answer = (_: string[]) => {};
    const results = new SpellResults(() => new Promise((done) => (answer = done)));
    const first = results.request(["goed"]);
    results.clear();
    answer(["goed"]);
    await first;
    expect(results.isRight("goed")).toBeUndefined();
  });
});
