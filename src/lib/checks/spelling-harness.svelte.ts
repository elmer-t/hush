// Loaded by scripts/check-spelling.cjs through the Vite dev server: mounts the editor, in
// Source or Live, above Settings, which share the spelling choices as they do in the app.
// Nothing in the app imports it, so it is not in the build.
import "../../app.css";
import { flushSync, mount, unmount } from "svelte";
import { EditorView } from "@codemirror/view";
import MarkdownEditor from "$lib/MarkdownEditor.svelte";
import Settings from "$lib/Settings.svelte";
import type { EditorMode } from "$lib/layout";
import { misspelledAt } from "$lib/spellCheck";
import { spelling } from "$lib/spelling.svelte";

let mounted: Record<string, any>[] = [];

(window as any).__mountSpelling = (doc: string, mode: EditorMode) => {
  for (const c of mounted) void unmount(c);
  document.body.innerHTML = `<div id="editor" style="height:420px;width:800px"></div><div id="settings" style="width:800px"></div>`;
  const editor: any = mount(MarkdownEditor, { target: document.getElementById("editor")!, props: { doc, mode, onchange: () => {} } });
  mounted = [editor, mount(Settings, { target: document.getElementById("settings")!, props: { onreviewtag: () => {} } })];
  flushSync();
  const view = EditorView.findFromDOM(document.querySelector<HTMLElement>(".cm-editor")!)!;
  return {
    view,
    find: (query: string) => editor.setFind({ query, caseSensitive: false, wholeWord: false, regexp: false, replace: "" }),
    insert: (from: number, to: number, insert: string) => view.dispatch({ changes: { from, to, insert } }),
    cursor: (at: number) => (view.focus(), view.dispatch({ selection: { anchor: at } })),
    at: (pos: number) => misspelledAt(view.state, pos),
    recheck: () => spelling.recheck(),
    /** Median ms of a keystroke with its layout, over `count`, with a pause for a check after every tenth. */
    async type(count: number) {
      const times: number[] = [];
      for (let i = 0; i < count; i++) {
        const at = view.state.selection.main.head;
        const start = performance.now();
        view.dispatch({ changes: { from: at, insert: "x" }, selection: { anchor: at + 1 }, userEvent: "input.type" });
        view.contentDOM.getBoundingClientRect();
        times.push(performance.now() - start);
        await new Promise((r) => setTimeout(r, i % 10 === 9 ? 350 : 5));
      }
      times.sort((a, b) => a - b);
      return { median: times[count >> 1], p95: times[Math.floor(count * 0.95)] };
    },
  };
};
