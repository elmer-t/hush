import { describe, expect, it } from "vitest";
import { EditorSelection, EditorState } from "@codemirror/state";
import { buildLive } from "$lib/liveDecorations";
import { liveLanguage } from "$lib/livePreview";
import { linkTargets, MissingLinkTracker } from "$lib/missingLinks";
import { markTableLinks, missingLinksField, setMissingLinks } from "$lib/missingLinkState";
import { parsed } from "$lib/testing/parsed";

/** A Live state for `doc` with the cursor at `^`, parsed in full. */
function stateOf(marked: string) {
  const at = marked.indexOf("^");
  const doc = marked.replace("^", "");
  return parsed(
    EditorState.create({ doc, selection: EditorSelection.cursor(Math.max(at, 0)), extensions: [liveLanguage(), missingLinksField] }),
  );
}

const all = (state: EditorState) => [{ from: 0, to: state.doc.length }];
const targets = (marked: string) => {
  const state = stateOf(marked);
  return linkTargets(state, all(state));
};

describe("the look of a wikilink", () => {
  /** The link texts of `marked` drawn as missing, when `missing` are the targets without a note. */
  function drawnMissing(marked: string, missing: string[]) {
    let state = stateOf(marked);
    state = state.update({ effects: setMissingLinks.of(new Set(missing)) }).state;
    return buildLive(state, all(state))
      .filter((s) => s.kind === "mark" && s.class.split(" ").includes("cm-live-wikilink-missing"))
      .map((s) => state.sliceDoc(s.from, (s as { to: number }).to));
  }

  it("is the missing one for a target without a note, and the usual one otherwise", () => {
    expect(drawnMissing("^Text [[Here]] and [[Gone]].", ["Gone"])).toEqual(["Gone"]);
    expect(drawnMissing("^Text [[Here]] and [[Gone]].", [])).toEqual([]);
  });

  it("goes by the note a link names, not by its heading or alias", () => {
    expect(drawnMissing("^Links: [[Gone#Part]] [[Gone|shown]] [[ Gone ]] [[dir/Gone]]", ["Gone"])).toEqual(["Gone#Part", "shown", "Gone"]);
    expect(drawnMissing("^Links: [[Here|Gone]] [[Here#Gone]]", ["Gone"])).toEqual([]);
  });

  it("stays a wikilink that opens: the class and the target are still there", () => {
    let state = stateOf("[[Gone]] ^");
    state = state.update({ effects: setMissingLinks.of(new Set(["Gone"])) }).state;
    expect(buildLive(state, all(state))).toContainEqual({
      kind: "mark",
      from: 2,
      to: 6,
      class: "cm-live-wikilink cm-live-wikilink-missing",
      attributes: { "data-target": "Gone" },
    });
  });

  it("is the usual one in an editor that does not look links up", () => {
    const state = parsed(EditorState.create({ doc: "[[Gone]] x", selection: { anchor: 10 }, extensions: [liveLanguage()] }));
    expect(buildLive(state, all(state)).filter((s) => s.kind === "mark").map((s) => s.kind === "mark" && s.class)).toEqual(["cm-live-wikilink"]);
  });
});

describe("a link being edited", () => {
  const MISSING = "cm-live-wikilink-missing";
  /** The link texts drawn as missing in `state`. */
  const missingIn = (state: EditorState) =>
    buildLive(state, all(state))
      .filter((s) => s.kind === "mark" && s.class.split(" ").includes(MISSING))
      .map((s) => state.sliceDoc(s.from, (s as { to: number }).to));
  const answer = (state: EditorState, missing: string[]) => parsed(state.update({ effects: setMissingLinks.of(new Set(missing)) }).state);
  const cursor = (state: EditorState, at: number) => parsed(state.update({ selection: { anchor: at } }).state);
  const type = (state: EditorState, at: number, insert: string, remove = 0) =>
    parsed(state.update({ changes: { from: at, to: at + remove, insert }, selection: { anchor: at + insert.length } }).state);

  it("keeps the missing look while its name is changed, until the cursor leaves", () => {
    // "See [[Gone]] and [[Here]]. ": Gone is at 6..10.
    let state = answer(stateOf("See [[Gone]] and [[Here]]. ^"), ["Gone"]);
    state = cursor(state, 10);
    expect(missingIn(state)).toEqual(["Gone"]);
    state = type(state, 9, "", 1);
    expect(missingIn(state)).toEqual(["Gon"]);
    state = type(state, 9, "g");
    expect(missingIn(state)).toEqual(["Gong"]);
    // Outside the link, it goes by its name again: no answer for `Gong` yet.
    state = cursor(state, state.doc.length);
    expect(missingIn(state)).toEqual([]);
  });

  it("keeps the usual look while its name is changed into a missing one", () => {
    let state = answer(stateOf("See [[Here]] and [[Gone]]. ^"), ["Gone", "Her"]);
    state = cursor(state, 10);
    state = type(state, 9, "", 1);
    expect(missingIn(state)).toEqual(["Gone"]);
    state = cursor(state, state.doc.length);
    expect(missingIn(state)).toEqual(["Her", "Gone"]);
  });

  it("keeps its look when text is typed in front of it and when the vault answers meanwhile", () => {
    let state = answer(stateOf("[[Gone]] and [[Here]]. ^"), ["Gone"]);
    state = cursor(state, 0);
    state = type(state, 0, "x");
    expect(missingIn(state)).toEqual(["Gone"]);
    state = answer(state, []);
    expect(missingIn(state)).toEqual(["Gone"]);
    state = cursor(state, state.doc.length);
    expect(missingIn(state)).toEqual([]);
  });

  it("has the usual look when it is new", () => {
    let state = answer(stateOf("Text ^"), ["New"]);
    state = type(state, 5, "[[New]]");
    expect(missingIn(state)).toEqual([]);
    // The cursor leaves: `New` is known to be missing.
    state = type(state, 12, " ");
    state = type(state, 13, "x");
    expect(missingIn(state)).toEqual(["New"]);
  });
});

describe("the targets to look up", () => {
  it("are the notes the links in the given ranges name, each once", () => {
    expect(targets("[[A]] [[B#h|x]] [[A|again]] [[ dir/C ]] ^")).toEqual(["A", "B", "dir/C"]);
    const state = stateOf("[[A]]\n\n[[B]]\n\n[[C]]\n\n^");
    const line = state.doc.line(3);
    expect(linkTargets(state, [{ from: line.from, to: line.to }])).toEqual(["B"]);
  });

  it("keep each spelling: the vault decides what matches", () => {
    expect(targets("[[note]] [[Note]] ^")).toEqual(["note", "Note"]);
  });

  it("leave out the link being typed or edited", () => {
    expect(targets("[[A]] and [[Ne^")).toEqual(["A"]);
    expect(targets("[[A]] and [[Ne^w]]")).toEqual(["A"]);
    expect(targets("[[A]] and [[New]]^")).toEqual(["A"]);
    expect(targets("[[A]] and [[New]] ^")).toEqual(["A", "New"]);
  });

  it("leave out what is not drawn as a link: frontmatter, code, embeds", () => {
    expect(targets("---\nrelated: [[F]]\n---\n\n[[A]] `[[C]]` ![[E]]\n\n```\n[[D]]\n```\n^")).toEqual(["A"]);
  });

  it("include the links in a table", () => {
    expect(targets("^Text\n\n| a | b |\n|---|---|\n| [[T]] | x |\n")).toEqual(["T"]);
  });
});

describe("looking targets up", () => {
  /** A tracker over a vault where `gone` are missing; `calls` are the batches asked. */
  function tracker(gone: string[], batch?: number) {
    const vault = { gone: new Set(gone) };
    const calls: string[][] = [];
    const changes: string[][] = [];
    const t = new MissingLinkTracker(
      async (asked) => {
        calls.push([...asked]);
        return asked.filter((a) => vault.gone.has(a));
      },
      (missing) => changes.push([...missing].sort()),
      batch,
    );
    return { t, calls, changes, vault };
  }

  it("asks once for the targets in view and reports the missing ones", async () => {
    const { t, calls, changes } = tracker(["Gone"]);
    await t.check(["Here", "Gone", "Here"]);
    expect(calls).toEqual([["Here", "Gone"]]);
    expect(changes).toEqual([["Gone"]]);
  });

  it("does not ask when there is nothing to ask", async () => {
    const { t, calls, changes } = tracker(["Gone"]);
    await t.check([]);
    expect(calls).toEqual([]);
    expect(changes).toEqual([]);
  });

  it("asks only for targets it has no answer for yet", async () => {
    const { t, calls, changes } = tracker(["Gone", "Also gone"]);
    await t.check(["Here", "Gone"]);
    await t.check(["Here", "Gone"]);
    await t.check(["Gone", "Also gone", "There"]);
    expect(calls).toEqual([
      ["Here", "Gone"],
      ["Also gone", "There"],
    ]);
    expect(changes).toEqual([["Gone"], ["Also gone", "Gone"]]);
  });

  it("does not report when nothing changed", async () => {
    const { t, changes } = tracker([]);
    await t.check(["Here"]);
    await t.check(["There"]);
    expect(changes).toEqual([]);
  });

  it("asks again for everything in view after notes changed, and keeps the old look until the answer", async () => {
    const { t, calls, changes, vault } = tracker(["Gone", "Later"]);
    await t.check(["Here", "Gone", "Later"]);
    vault.gone = new Set(["Here", "Later"]);
    t.invalidate();
    expect(changes).toEqual([["Gone", "Later"]]);
    await t.check(["Here", "Gone"]);
    expect(calls[1]).toEqual(["Here", "Gone"]);
    // `Later` is out of view: it keeps its look, and is asked for again when it comes into view.
    expect(changes[1]).toEqual(["Here", "Later"]);
    await t.check(["Here", "Later"]);
    expect(calls[2]).toEqual(["Later"]);
    expect(changes.length).toBe(2);
  });

  it("splits a large batch, one call after the other", async () => {
    const { t, calls } = tracker(["3"], 2);
    await t.check(["1", "2", "3", "4", "5"]);
    expect(calls).toEqual([["1", "2"], ["3", "4"], ["5"]]);
  });

  it("runs one lookup at a time; a check during it waits and uses the latest targets", async () => {
    const calls: string[][] = [];
    const release: (() => void)[] = [];
    const t = new MissingLinkTracker(
      (asked) => {
        calls.push([...asked]);
        return new Promise((done) => release.push(() => done([])));
      },
      () => {},
    );
    const first = t.check(["A"]);
    void t.check(["A", "B"]);
    void t.check(["A", "C"]);
    expect(calls).toEqual([["A"]]);
    release[0]();
    await new Promise((r) => setTimeout(r));
    expect(calls).toEqual([["A"], ["C"]]);
    release[1]();
    await first;
    expect(calls.length).toBe(2);
  });

  it("drops an answer that notes changed under, and asks again", async () => {
    const calls: string[][] = [];
    const changes: string[][] = [];
    const answers: string[][] = [["Gone"], []];
    const release: (() => void)[] = [];
    const t = new MissingLinkTracker(
      (asked) => {
        calls.push([...asked]);
        const answer = answers[calls.length - 1];
        return new Promise((done) => release.push(() => done(answer)));
      },
      (missing) => changes.push([...missing]),
    );
    const done = t.check(["Gone"]);
    // The note is created while the first answer is on its way.
    t.invalidate();
    release[0]();
    await new Promise((r) => setTimeout(r));
    expect(changes).toEqual([]);
    release[1]();
    await done;
    expect(calls).toEqual([["Gone"], ["Gone"]]);
    expect(changes).toEqual([]);
  });

  it("leaves the links as they are when the lookup fails, and asks again next time", async () => {
    let fail = true;
    const calls: string[][] = [];
    const changes: string[][] = [];
    const t = new MissingLinkTracker(
      async (asked) => {
        calls.push([...asked]);
        if (fail) throw new Error("vault locked");
        return asked;
      },
      (missing) => changes.push([...missing]),
    );
    await t.check(["Gone"]);
    expect(changes).toEqual([]);
    fail = false;
    await t.check(["Gone"]);
    expect(calls.length).toBe(2);
    expect(changes).toEqual([["Gone"]]);
  });
});

describe("links in a rendered table", () => {
  /** A stand-in for the `<a>` elements `markdown.ts` renders. */
  function anchor(target: string) {
    const classes = new Set(["wikilink", "cm-live-wikilink"]);
    return {
      dataset: { target },
      classList: { toggle: (c: string, on: boolean) => (on ? classes.add(c) : classes.delete(c)) },
      missing: () => classes.has("cm-live-wikilink-missing"),
    };
  }

  it("get and lose the missing look with the answer", () => {
    const links = [anchor("Gone"), anchor("Here")];
    const root = { querySelectorAll: () => links } as unknown as ParentNode;
    markTableLinks(root, new Set(["Gone"]));
    expect(links.map((l) => l.missing())).toEqual([true, false]);
    markTableLinks(root, new Set(["Here"]));
    expect(links.map((l) => l.missing())).toEqual([false, true]);
  });
});
