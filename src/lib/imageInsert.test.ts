import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";
import { history, undo, redo } from "@codemirror/commands";
import {
  embedText,
  finishInsertion,
  imageInsertion,
  isImagePaste,
  mayBeImage,
  MAX_IMAGE_BYTES,
  NOT_AN_IMAGE,
  pastedName,
  refusalMessage,
  refusalReason,
  sieve,
  TOO_LARGE,
  trackInsertion,
  wantedPasteName,
} from "$lib/imageInsert";

const file = (name: string, type = "", size = 10) => ({ name, type, size });
const hooks = { store: async () => ({ name: "" }), stored: () => {}, report: () => {} };
const stateOf = (doc: string) => EditorState.create({ doc, extensions: [history(), imageInsertion(hooks)] });

describe("what is an image to insert (#325)", () => {
  it("names a pasted bitmap like Obsidian, in local time", () => {
    const at = new Date(2026, 11, 10, 12, 58, 31);
    expect(pastedName(at)).toBe("Pasted image 20261210125831.png");
    expect(pastedName(new Date(2027, 0, 2, 3, 4, 5), "image/jpeg")).toBe("Pasted image 20270102030405.jpg");
    expect(pastedName(at, "image/webp")).toBe("Pasted image 20261210125831.webp");
    expect(pastedName(at, "image/bmp")).toBe("Pasted image 20261210125831.png");
  });

  it("gives a clipboard bitmap that name and lets a copied file keep its own", () => {
    const at = new Date(2026, 11, 10, 12, 58, 31);
    expect(wantedPasteName(file("image.png", "image/png"), at)).toBe("Pasted image 20261210125831.png");
    expect(wantedPasteName(file("", "image/png"), at)).toBe("Pasted image 20261210125831.png");
    expect(wantedPasteName(file("Holiday.jpg", "image/jpeg"), at)).toBe("Holiday.jpg");
  });

  it("goes by the type, and by the name only without one", () => {
    expect(mayBeImage(file("a.png", "image/png"))).toBe(true);
    expect(mayBeImage(file("a", "image/JPEG"))).toBe(true);
    expect(mayBeImage(file("a.WEBP"))).toBe(true);
    expect(mayBeImage(file("a.png", "application/pdf"))).toBe(false);
    expect(mayBeImage(file("a.svg", "image/svg+xml"))).toBe(false);
    expect(mayBeImage(file("a.bmp", "image/bmp"))).toBe(false);
    expect(mayBeImage(file("report.pdf"))).toBe(false);
    expect(mayBeImage(file("png"))).toBe(false);
  });

  it("refuses what cannot be an image, and an image over the cap, without reading them", () => {
    const files = [file("a.png", "image/png"), file("report.pdf", "application/pdf"), file("big.jpg", "image/jpeg", MAX_IMAGE_BYTES + 1), file("b.gif", "image/gif", MAX_IMAGE_BYTES)];
    const { images, refused } = sieve(files);
    expect(images.map((f) => f.name)).toEqual(["a.png", "b.gif"]);
    expect(refused).toEqual([
      { name: "report.pdf", reason: NOT_AN_IMAGE },
      { name: "big.jpg", reason: TOO_LARGE },
    ]);
  });

  it("pastes the text when a paste holds text and an image", () => {
    const image = file("image.png", "image/png");
    expect(isImagePaste({ text: "", files: [image] })).toBe(true);
    expect(isImagePaste({ text: "a cell", files: [image] })).toBe(false);
    expect(isImagePaste({ text: "", files: [] })).toBe(false);
    expect(isImagePaste({ text: "", files: [file("report.pdf", "application/pdf")] })).toBe(false);
    // A picture Hush does not store is still an image paste: the user is told why.
    expect(isImagePaste({ text: "", files: [file("image.bmp", "image/bmp")] })).toBe(true);
    expect(sieve([file("image.bmp", "image/bmp")]).refused).toEqual([{ name: "image.bmp", reason: NOT_AN_IMAGE }]);
  });

  it("names everything that was not inserted in one message", () => {
    expect(refusalMessage([])).toBe("");
    expect(refusalMessage([{ name: "report.pdf", reason: NOT_AN_IMAGE }])).toBe("Not inserted: report.pdf (not a JPEG, PNG, GIF or WebP image).");
    expect(
      refusalMessage([
        { name: "a.pdf", reason: NOT_AN_IMAGE },
        { name: "big.jpg", reason: TOO_LARGE },
        { name: "b.txt", reason: NOT_AN_IMAGE },
      ]),
    ).toBe("Not inserted: a.pdf, b.txt (not a JPEG, PNG, GIF or WebP image); big.jpg (larger than 25 MB).");
  });

  it("puts the backend's refusals in the same words", () => {
    expect(refusalReason({ kind: "unsupportedImage", message: "x" })).toBe(NOT_AN_IMAGE);
    expect(refusalReason({ kind: "imageTooLarge", message: "x" })).toBe(TOO_LARGE);
    expect(refusalReason({ kind: "locked", message: "the vault is locked" })).toBe("the vault is locked");
  });
});

describe("where the embed goes (#325)", () => {
  it("puts one image in the line and several on lines of their own", () => {
    expect(embedText(["a.png"], "text ", " more")).toBe("![[a.png]]");
    expect(embedText(["a.png", "b.png"], "", "")).toBe("![[a.png]]\n![[b.png]]");
    expect(embedText(["a.png", "b.png"], "text ", " more")).toBe("\n![[a.png]]\n![[b.png]]\n");
    expect(embedText(["a.png", "b.png"], "  ", "")).toBe("![[a.png]]\n![[b.png]]");
    expect(embedText([], "x", "y")).toBe("");
  });

  it("inserts at the place the action started, also after typing there and before it", () => {
    let state = stateOf("one two");
    const { id, spec } = trackInsertion(4, 4);
    state = state.update(spec).state;
    // Typed at the place, and before it, while the image was being stored.
    state = state.update({ changes: { from: 4, insert: "typed " } }).state;
    state = state.update({ changes: { from: 0, insert: ">> " } }).state;
    const done = state.update(finishInsertion(state, id, ["a.png"])).state;
    expect(done.doc.toString()).toBe(">> one ![[a.png]]typed two");
  });

  it("moves the cursor after the embed only when it still waits at the place", () => {
    const start = EditorState.create({ doc: "one two", selection: { anchor: 4 }, extensions: [history(), imageInsertion(hooks)] });
    const { id, spec } = trackInsertion(4, 4);
    const waiting = start.update(spec).state;
    expect(waiting.update(finishInsertion(waiting, id, ["a.png"])).state.selection.main.head).toBe("one ![[a.png]]".length);
    // The user went on typing: the cursor stays after what was typed.
    const typed = waiting.update({ changes: { from: 4, insert: "abc" }, selection: { anchor: 7 } }).state;
    const done = typed.update(finishInsertion(typed, id, ["a.png"])).state;
    expect(done.doc.toString()).toBe("one ![[a.png]]abctwo");
    expect(done.selection.main.head).toBe("one ![[a.png]]abc".length);
  });

  it("replaces the selection a paste started on, as far as it is still there", () => {
    let state = stateOf("keep [old] keep");
    const { id, spec } = trackInsertion(5, 10);
    state = state.update(spec).state;
    expect(state.update(finishInsertion(state, id, ["a.png"])).state.doc.toString()).toBe("keep ![[a.png]] keep");
    // The selected text was deleted meanwhile: the embed goes where it was.
    const cut = state.update({ changes: { from: 3, to: 12 } }).state;
    expect(cut.update(finishInsertion(cut, id, ["a.png"])).state.doc.toString()).toBe("kee![[a.png]]eep");
  });

  it("is one undo step for all images of one action", () => {
    let state = stateOf("text");
    const { id, spec } = trackInsertion(4, 4);
    state = state.update(spec).state;
    state = state.update(finishInsertion(state, id, ["a.png", "b.png"])).state;
    expect(state.doc.toString()).toBe("text\n![[a.png]]\n![[b.png]]");
    let undone = state;
    undo({ state, dispatch: (tr) => (undone = tr.state) });
    expect(undone.doc.toString()).toBe("text");
    let redone = undone;
    redo({ state: undone, dispatch: (tr) => (redone = tr.state) });
    expect(redone.doc.toString()).toBe("text\n![[a.png]]\n![[b.png]]");
  });

  it("inserts nothing when no image was stored, and only once", () => {
    let state = stateOf("text");
    const { id, spec } = trackInsertion(2, 2);
    state = state.update(spec).state;
    const none = state.update(finishInsertion(state, id, [])).state;
    expect(none.doc.toString()).toBe("text");
    expect(none.update(finishInsertion(none, id, ["a.png"])).state.doc.toString()).toBe("text");
  });
});
