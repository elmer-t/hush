// Cost of a spelling check, and of a keystroke with underlines in the note (#319), run with
// `npm run test:perf`. scripts/check-spelling.cjs measures the same with a real editor.
import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";
import { liveLanguage } from "$lib/livePreview";
import { setWrong, underlines } from "$lib/spellCheck";
import { findWords, misspelled } from "$lib/spellWords";
import { parsed } from "$lib/testing/parsed";

const LINES = Array.from({ length: 5000 }, (_, i) =>
  i % 10 === 0 ? `## Heading ${i}` : `Line ${i} with **bold**, *em*, \`code\`, [[Link ${i}|alias]] and [a link](https://x.com/${i}) in auto's.`,
);

describe("performance", () => {
  it("types into a 5,000-line note as quickly with underlines as without", () => {
    const typing = (checking: boolean) => {
      let state = parsed(EditorState.create({ doc: LINES.join("\n"), extensions: [liveLanguage(), checking ? underlines : []] }));
      if (checking) {
        const words = findWords(state, [{ from: state.doc.line(2470).from, to: state.doc.line(2530).to }]);
        state = state.update({ effects: setWrong.of(words) }).state;
        expect(state.field(underlines).wrong.size).toBeGreaterThan(300);
      }
      let at = state.doc.line(2500).to;
      const times: number[] = [];
      for (let i = 0; i < 200; i++) {
        const start = performance.now();
        state = state.update({ changes: { from: at, insert: "x" }, selection: { anchor: ++at } }).state;
        times.push(performance.now() - start);
      }
      return times.sort((a, b) => a - b)[times.length >> 1];
    };
    typing(true);
    const [off, on] = [typing(false), typing(true)];
    console.log(`keystroke, state only: median ${off.toFixed(2)} ms without, ${on.toFixed(2)} ms with every visible word underlined`);
    expect(on).toBeLessThan(8);
  });

  it("finds the visible words of a 5,000-line note quickly", () => {
    const state = parsed(EditorState.create({ doc: LINES.join("\n"), extensions: [liveLanguage()] }));
    const visible = [{ from: state.doc.line(2470).from, to: state.doc.line(2530).to }];
    const times: number[] = [];
    let count = 0;
    for (let i = 0; i < 100; i++) {
      const start = performance.now();
      const words = findWords(state, visible);
      misspelled(words, (w) => w !== "alias");
      times.push(performance.now() - start);
      count = words.length;
    }
    times.sort((a, b) => a - b);
    const median = times[times.length >> 1];
    console.log(`spelling, ${count} visible words: median ${median.toFixed(2)} ms, max ${times[times.length - 1].toFixed(2)} ms per check`);
    expect(count).toBeGreaterThan(300);
    expect(median).toBeLessThan(8);
  });
});
