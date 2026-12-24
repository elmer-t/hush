// Frame-budget check, run with `npm run test:perf`, not `npm test`: a 16 ms budget
// measured on a busy or shared machine says little. See vitest.perf.config.js.
import { describe, expect, it } from "vitest";
import { EditorState, type Extension } from "@codemirror/state";
import { buildLive } from "$lib/liveDecorations";
import { liveLanguage } from "$lib/livePreview";
import { linkTargets } from "$lib/missingLinks";
import { missingLinksField, setMissingLinks } from "$lib/missingLinkState";
import { parsed } from "$lib/testing/parsed";

// Links to missing notes (#322) in a note of 1,000 wikilinks, a third of them missing: what
// opening it and typing in it cost with the lookup's state in the editor, next to the same
// without. The call to the vault is not in here: it runs after a pause, off the keystroke.

const LINKS = 1000;
// One paragraph per link, as notes have them: one paragraph of 1,000 lines is parsed again as a whole on each keystroke.
const lines = Array.from({ length: LINKS }, (_, i) => `Line ${i} with **bold** and a link to [[Note ${i}|note ${i}]] in it.`);
const missing = new Set(Array.from({ length: LINKS }, (_, i) => `Note ${i}`).filter((_, i) => i % 3 === 0));

const median = (times: number[]) => times.sort((a, b) => a - b)[times.length >> 1];

/** The 61 lines around the cursor, as the editor draws about a screen. */
function visible(state: EditorState) {
  const line = state.doc.lineAt(state.selection.main.head);
  const first = state.doc.line(Math.max(1, line.number - 30));
  const last = state.doc.line(Math.min(state.doc.lines, line.number + 30));
  return [{ from: first.from, to: last.to }];
}

function open(extensions: Extension[]) {
  const start = performance.now();
  let state = parsed(EditorState.create({ doc: lines.join("\n\n"), extensions: [liveLanguage(), ...extensions] }));
  if (extensions.length) state = state.update({ effects: setMissingLinks.of(missing) }).state;
  buildLive(state, visible(state));
  return { state, took: performance.now() - start };
}

function typing(state: EditorState) {
  state = state.update({ selection: { anchor: state.doc.line(LINKS).to } }).state;
  const times: number[] = [];
  for (let i = 0; i < 50; i++) {
    const start = performance.now();
    const at = state.selection.main.head;
    state = state.update({ changes: { from: at, insert: "x" }, selection: { anchor: at + 1 } }).state;
    state = parsed(state, visible(state)[0].to, 1000);
    buildLive(state, visible(state));
    times.push(performance.now() - start);
  }
  return median(times);
}

describe("performance of missing links", () => {
  it("opens a note with 1,000 wikilinks as quickly as before", () => {
    // The first runs load and compile the parser; they are not what is compared.
    for (let i = 0; i < 3; i++) open([missingLinksField]);
    const without = median(Array.from({ length: 15 }, () => open([]).took));
    const withLookup = median(Array.from({ length: 15 }, () => open([missingLinksField]).took));
    console.log(`1,000 wikilinks, opening: median ${without.toFixed(2)} ms without, ${withLookup.toFixed(2)} ms with the missing links drawn`);
    expect(withLookup).toBeLessThan(without + 16);
  });

  it("types into it quickly", () => {
    const without = typing(open([]).state);
    const withLookup = typing(open([missingLinksField]).state);
    console.log(`1,000 wikilinks, typing: median ${without.toFixed(2)} ms without, ${withLookup.toFixed(2)} ms with, per keystroke`);
    expect(withLookup).toBeLessThan(16);
  });

  it("collects the targets to look up within a frame, for a screen and for the whole note", () => {
    const { state } = open([missingLinksField]);
    const screen = median(Array.from({ length: 50 }, () => {
      const start = performance.now();
      linkTargets(state, visible(state));
      return performance.now() - start;
    }));
    const whole = median(Array.from({ length: 20 }, () => {
      const start = performance.now();
      expect(linkTargets(state, [{ from: 0, to: state.doc.length }]).length).toBe(LINKS);
      return performance.now() - start;
    }));
    console.log(`1,000 wikilinks, collecting targets: median ${screen.toFixed(2)} ms for a screen, ${whole.toFixed(2)} ms for the whole note`);
    expect(screen).toBeLessThan(4);
    expect(whole).toBeLessThan(16);
  });
});
