// Loaded by scripts/check-images.cjs through the Vite dev server: mounts the Live editor and
// the Source editor side by side on one note, outside the app, with the backend mocked by the
// check. Nothing in the app imports it, so it is not in the build.
import "../../app.css";
import { mount, unmount } from "svelte";
import MarkdownEditor from "$lib/MarkdownEditor.svelte";

(window as any).__mountImages = (body: string) => {
  document.body.innerHTML = `
    <div style="display:grid;grid-template-columns:1fr 1fr;gap:8px;height:100vh">
      <div id="live" style="overflow:auto"></div>
      <div id="source" style="overflow:auto"></div>
    </div>`;
  const el = (id: string) => document.getElementById(id)!;
  const state = { live: body, errors: [] as string[] };
  const apps = [
    mount(MarkdownEditor, {
      target: el("live"),
      props: { doc: body, mode: "live", onchange: (doc: string) => (state.live = doc), onimageerror: (message: string) => state.errors.push(message) },
    }),
    mount(MarkdownEditor, { target: el("source"), props: { doc: body, mode: "source", onchange: () => {} } }),
  ];
  return {
    /** The Live editor's document as last reported. */
    doc: () => state.live,
    /** The messages about images that were not inserted. */
    errors: () => state.errors,
    live: apps[0] as any,
    unmount: () => apps.forEach((a) => unmount(a)),
  };
};
