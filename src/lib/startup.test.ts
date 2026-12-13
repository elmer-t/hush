import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: string[] = [];
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    calls.push(cmd);
    return cmd === "last_opened_note" ? null : [];
  },
}));

const { api } = await import("$lib/api");
const { shownTimings, startup } = await import("$lib/startup");

const tick = () => new Promise((done) => setTimeout(done, 0));

describe("the startup gate", () => {
  beforeEach(() => {
    calls.length = 0;
    startup.release();
  });

  it("sends the last opened note and the folders before the other startup commands", async () => {
    startup.hold();
    // In the order the workspace's components ask: the note comes last.
    const others = [api.sidebarView(), api.searchFacets(), api.recentOpenedNotes(), api.trashCount(), api.autoLockMinutes()];
    const folders = api.folders();
    const note = api.lastOpenedNote();
    await tick();
    expect(calls).toEqual(["folders", "last_opened_note"]);
    await note;
    startup.release();
    await Promise.all([...others, folders]);
    expect(calls.slice(0, 2)).toEqual(["folders", "last_opened_note"]);
    expect(calls.slice(2)).toEqual(["sidebar_view", "search_facets", "recent_opened_notes", "trash_count", "auto_lock_minutes"]);
  });

  it("lets everything through when not held", async () => {
    await api.searchFacets();
    expect(calls).toEqual(["search_facets"]);
  });

  it("never holds a save or a lock", async () => {
    startup.hold();
    void api.saveNote(1, "text");
    void api.touch();
    await tick();
    expect(calls).toEqual(["save_note", "touch"]);
  });
});

describe("the open timings", () => {
  it("measure from the Unlock click and from open_vault returning", () => {
    expect(shownTimings({ clickedAt: 100, openedAt: 3100 }, 7800, 7900, true)).toEqual({ totalMs: 7800, noteMs: 4700, showMs: 100, note: true });
    expect(shownTimings({ clickedAt: null, openedAt: null }, 1, 2, true)).toBeNull();
  });
});
