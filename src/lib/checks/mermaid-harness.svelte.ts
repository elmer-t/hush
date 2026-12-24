// Loaded by scripts/check-mermaid.cjs, check-link-bar.cjs and check-missing-links.cjs through
// the Vite dev server: mounts the Live editor alone, outside the app. Nothing in the app
// imports it, so it is not in the build.
import "../../app.css";
import { mount, unmount } from "svelte";
import MarkdownEditor from "$lib/MarkdownEditor.svelte";
import { invalidateMissingLinks } from "$lib/missingLinks";

/** `height`: of the editor, in px. CodeMirror only draws what is in view, so a check that reads every diagram of a note needs it tall (and the window too). */
(window as any).__mountLive = (body: string, height = 700) => {
  document.body.innerHTML = `<div id="scroller" style="height:${height}px;width:900px"></div>`;
  const app: any = mount(MarkdownEditor, {
    target: document.getElementById("scroller")!,
    props: { doc: body, mode: "live", onchange: () => {} },
  });
  // `set` changes the note as typing does: one change covering only what differs.
  // `notesChanged` is what the app does when notes come or go (#322). From here, so that it
  // reaches the editor's own copy of the module, which a hot reload can make a second one.
  return { set: (b: string) => app.replace(b), notesChanged: invalidateMissingLinks, unmount: () => unmount(app) };
};
