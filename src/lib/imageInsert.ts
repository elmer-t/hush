import { StateEffect, StateField, type EditorState, type Extension, type TransactionSpec } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { IMAGE_EXTENSIONS } from "$lib/imageEmbed";

/**
 * Getting images into a note (#325): pasting, dropping a file on the editor and choosing a
 * file all store the image in the vault and insert `![[name]]` where the action started.
 * The backend decides what an image is and what it is called; this module only keeps
 * files that cannot be one from being read, and remembers where the embed goes while the
 * image is being stored.
 */

/** The most the backend stores per image (`image::MAX_IMAGE_BYTES`). */
export const MAX_IMAGE_BYTES = 25 * 1024 * 1024;

const TYPES = ["image/jpeg", "image/png", "image/gif", "image/webp"];

/** A file as far as this module looks at it: a `File`, or a stand-in in a test. */
export type FileLike = { name: string; type: string; size: number };

/** Why an image was not inserted, in words that finish "… (reason)". */
export type Refusal = { name: string; reason: string };

export const NOT_AN_IMAGE = "not a JPEG, PNG, GIF or WebP image";
export const TOO_LARGE = "larger than 25 MB";

/** `Pasted image 20261210125831.png`: Obsidian's name for a pasted bitmap, in local time. */
export function pastedName(now: Date, type = "image/png"): string {
  const two = (n: number) => String(n).padStart(2, "0");
  const stamp = `${now.getFullYear()}${two(now.getMonth() + 1)}${two(now.getDate())}${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`;
  const ext = type === "image/jpeg" ? "jpg" : TYPES.includes(type) ? type.slice(6) : "png";
  return `Pasted image ${stamp}.${ext}`;
}

/**
 * Whether `file` may be one of the four formats, by its type or, without one, its name.
 * Only a first sieve, so a PDF or a video is not read into memory: the backend decides
 * by the bytes.
 */
export function mayBeImage(file: FileLike): boolean {
  if (file.type) return TYPES.includes(file.type.toLowerCase());
  const dot = file.name.lastIndexOf(".");
  return dot >= 0 && IMAGE_EXTENSIONS.includes(file.name.slice(dot + 1).toLowerCase());
}

/** `files` split into those to store and those refused without reading them. */
export function sieve<F extends FileLike>(files: readonly F[]): { images: F[]; refused: Refusal[] } {
  const images: F[] = [];
  const refused: Refusal[] = [];
  for (const file of files) {
    if (!mayBeImage(file)) refused.push({ name: file.name, reason: NOT_AN_IMAGE });
    else if (file.size > MAX_IMAGE_BYTES) refused.push({ name: file.name, reason: TOO_LARGE });
    else images.push(file);
  }
  return { images, refused };
}

/** What a paste holds, as far as it matters here. */
export type Clipboard = { text: string; files: readonly FileLike[] };

/**
 * Whether a paste is an image paste: it holds a picture and no text. A copy from Word or
 * Excel holds text and a picture of it; the text is what is pasted. A picture of a format
 * Hush does not store (a BMP, a TIFF) counts too, so that the user is told why nothing came.
 */
export function isImagePaste(clipboard: Clipboard): boolean {
  return clipboard.text === "" && clipboard.files.some((f) => f.type.toLowerCase().startsWith("image/") || mayBeImage(f));
}

/**
 * The name to ask for a pasted file. A bitmap from the clipboard (a screenshot, "Copy
 * image") arrives as a file the browser calls `image.png`; a file copied in Explorer or
 * Finder has its own name and keeps it.
 */
export function wantedPasteName(file: FileLike, now: Date): string {
  return /^image\.[a-z]+$/i.test(file.name) || !file.name ? pastedName(now, file.type) : file.name;
}

/** One message for everything that was not inserted, grouped by reason. */
export function refusalMessage(refused: readonly Refusal[]): string {
  const byReason = new Map<string, string[]>();
  for (const r of refused) byReason.set(r.reason, [...(byReason.get(r.reason) ?? []), r.name]);
  const parts = [...byReason].map(([reason, names]) => `${names.join(", ")} (${reason})`);
  return parts.length ? `Not inserted: ${parts.join("; ")}.` : "";
}

/** The reason for a failed store, from the backend's error. */
export function refusalReason(e: unknown): string {
  const error = e as { kind?: string; message?: string } | null;
  if (error?.kind === "unsupportedImage") return NOT_AN_IMAGE;
  if (error?.kind === "imageTooLarge") return TOO_LARGE;
  return error?.message ?? String(e);
}

/**
 * The text that embeds `names` between `before` and `after`, the rest of the line on each
 * side: one image goes in the line, several get a line each.
 */
export function embedText(names: readonly string[], before: string, after: string): string {
  const embeds = names.map((name) => `![[${name}]]`);
  if (embeds.length <= 1) return embeds.join("");
  return (before.trim() ? "\n" : "") + embeds.join("\n") + (after.trim() ? "\n" : "");
}

type Pending = { id: number; from: number; to: number };
const track = StateEffect.define<Pending>();
const forget = StateEffect.define<number>();

/**
 * Where each image being stored will go. The places move with the edits made in the
 * meantime: text typed at the place stays after the embed, and a selection that was to be
 * replaced shrinks to what is left of it.
 */
const pendingField = StateField.define<readonly Pending[]>({
  create: () => [],
  update(value, tr) {
    let next = value;
    if (tr.docChanged && value.length) {
      next = value.map((p) => {
        if (p.from === p.to) {
          const at = tr.changes.mapPos(p.from, -1);
          return { id: p.id, from: at, to: at };
        }
        const from = tr.changes.mapPos(p.from, 1);
        return { id: p.id, from, to: Math.max(from, tr.changes.mapPos(p.to, -1)) };
      });
    }
    for (const e of tr.effects) {
      if (e.is(track)) next = [...next, e.value];
      if (e.is(forget)) next = next.filter((p) => p.id !== e.value);
    }
    return next;
  },
});

let lastId = 0;

/** Remembers `from..to` as the place of an insertion; the id finds it again. */
export function trackInsertion(from: number, to: number): { id: number; spec: TransactionSpec } {
  const id = ++lastId;
  return { id, spec: { effects: track.of({ id, from, to }) } };
}

/**
 * The change that ends insertion `id`: `names` embedded at its place, as one undo step.
 * The cursor goes after the embed if it is still at that place; a user who went on typing
 * or moved away keeps the cursor where it is. With no names it only forgets the place.
 */
export function finishInsertion(state: EditorState, id: number, names: readonly string[]): TransactionSpec {
  const place = state.field(pendingField).find((p) => p.id === id);
  const effects = forget.of(id);
  if (!place || !names.length) return { effects };
  const line = state.doc.lineAt(place.from);
  const end = state.doc.lineAt(place.to);
  const insert = embedText(names, state.sliceDoc(line.from, place.from), state.sliceDoc(place.to, end.to));
  const changes = { from: place.from, to: place.to, insert };
  const { from, to } = state.selection.main;
  const waiting = state.selection.ranges.length === 1 && from === place.from && to === place.to;
  if (!waiting) return { changes, effects, userEvent: "input.paste" };
  return { changes, selection: { anchor: place.from + insert.length }, effects, userEvent: "input.paste", scrollIntoView: true };
}

/** An image to store: what to call it in a message, and how to store it. */
export type ImageJob = { label: string; store: () => Promise<{ name: string }> };

/** What the insertion needs from outside the editor. */
export type ImageInsertion = {
  /** Stores image bytes under a wanted name and answers with the name it got. */
  store(bytes: Uint8Array, wanted: string): Promise<{ name: string }>;
  /** An image was stored under `name`: an embed that showed "not found" must ask again. */
  stored(name: string): void;
  /** Tells the user what was not inserted; an empty message clears an earlier one. */
  report(message: string): void;
};

/**
 * Stores `jobs` one after the other and then embeds the ones that worked at `from..to`,
 * as that place is by then. The editor stays usable meanwhile. If it is gone when the
 * images are stored (the note was switched), nothing is inserted.
 */
export async function insertImages(view: EditorView, from: number, to: number, jobs: readonly ImageJob[], refused: readonly Refusal[], hooks: ImageInsertion) {
  const failed = [...refused];
  if (!jobs.length) return hooks.report(refusalMessage(failed));
  const { id, spec } = trackInsertion(from, to);
  view.dispatch(spec);
  const names: string[] = [];
  for (const job of jobs) {
    try {
      const { name } = await job.store();
      hooks.stored(name);
      names.push(name);
    } catch (e) {
      failed.push({ name: job.label, reason: refusalReason(e) });
    }
  }
  if (!view.dom.isConnected) return;
  view.dispatch(finishInsertion(view.state, id, names));
  hooks.report(refusalMessage(failed));
}

const fileJob = (file: File, wanted: string, hooks: ImageInsertion): ImageJob => ({
  label: file.name || wanted,
  store: async () => hooks.store(new Uint8Array(await file.arrayBuffer()), wanted),
});

/**
 * Pasting and dropping images in the editor. Anything that is not an image paste or a
 * drop of files is left to the editor: text is pasted and dropped as before.
 */
export function imageInsertion(hooks: ImageInsertion): Extension {
  return [
    pendingField,
    EditorView.domEventHandlers({
      paste(event, view) {
        const data = event.clipboardData;
        if (!data || view.state.readOnly) return false;
        const files = [...data.files];
        if (!isImagePaste({ text: data.getData("text/plain"), files })) return false;
        event.preventDefault();
        const { images, refused } = sieve(files);
        const now = new Date();
        const { from, to } = view.state.selection.main;
        void insertImages(view, from, to, images.map((f) => fileJob(f, wantedPasteName(f, now), hooks)), refused, hooks);
        return true;
      },
      dragover(event) {
        // Without this the browser refuses the drop, or opens the file in place of the app.
        if (!event.dataTransfer?.types.includes("Files")) return false;
        event.preventDefault();
        return true;
      },
      drop(event, view) {
        const files = [...(event.dataTransfer?.files ?? [])];
        if (!files.length) return false;
        event.preventDefault();
        if (view.state.readOnly) return true;
        const at = view.posAtCoords({ x: event.clientX, y: event.clientY }) ?? view.state.selection.main.head;
        const { images, refused } = sieve(files);
        void insertImages(view, at, at, images.map((f) => fileJob(f, f.name, hooks)), refused, hooks);
        return true;
      },
    }),
  ];
}
