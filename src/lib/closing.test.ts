import { describe, expect, it } from "vitest";
import { Closing, lockSummary } from "$lib/closing.svelte";

/** A call held open until `release` is called. */
function held() {
  let release!: () => void;
  const promise = new Promise<void>((done) => (release = done));
  return { call: () => promise, release };
}

const tick = () => new Promise((done) => setTimeout(done, 0));

describe("locking", () => {
  it("hides the notes before anything is awaited, then names each step", async () => {
    const c = new Closing();
    const stop = held();
    const flush = held();
    const lock = held();
    let sent: unknown = null;
    const done = c.lock({
      stop: stop.call,
      flush: flush.call,
      flushGraph: async () => {},
      lock: (frontend) => ((sent = { ...frontend }), lock.call()),
    });
    // Synchronously: nothing has been answered yet.
    expect(c.hidden).toBe(true);
    expect(c.title).toBe("Locking the vault");
    expect(c.text).toBe("Stopping the search");
    stop.release();
    await tick();
    expect(c.text).toBe("Saving the open note");
    flush.release();
    await tick();
    expect(c.text).toBe("Waiting for background work");
    expect(sent).toMatchObject({ saveMs: expect.any(Number), graphMs: expect.any(Number) });
    // The backend reports its steps while the lock call is open.
    c.progress({ reason: "manual", step: "close", timings: null });
    expect(c.text).toBe("Closing the vault");
    lock.release();
    await done;
    expect(c.hidden).toBe(true);
  });

  it("hides the notes when auto-lock announces itself, and shows them again if it backs off", () => {
    const c = new Closing();
    c.progress({ reason: "idle", step: "start", timings: null });
    expect(c.hidden).toBe(true);
    c.progress({ reason: "idle", step: "wait", timings: null });
    expect(c.text).toBe("Waiting for background work");
    c.progress({ reason: "idle", step: "cancelled", timings: null });
    expect(c.hidden).toBe(false);
  });

  it("a cancelled auto-lock doesn't undo a lock the user asked for", () => {
    const c = new Closing();
    void c.lock({ stop: () => new Promise(() => {}), flush: async () => {}, flushGraph: async () => {}, lock: async () => {} });
    c.progress({ reason: "idle", step: "start", timings: null });
    c.progress({ reason: "idle", step: "cancelled", timings: null });
    expect(c.hidden).toBe(true);
  });
});

describe("closing", () => {
  it("hides the notes at once, saves, then quits", async () => {
    const c = new Closing();
    const flush = held();
    let exited = false;
    const done = c.close({ flush: flush.call, exit: async () => void (exited = true) });
    expect(c.hidden).toBe(true);
    expect(c.title).toBe("Closing Hush");
    expect(c.text).toBe("Saving the open note");
    expect(exited).toBe(false);
    flush.release();
    await done;
    expect(exited).toBe(true);
  });

  it("takes over a lock already running", () => {
    const c = new Closing();
    c.begin("lock");
    c.begin("close");
    expect(c.title).toBe("Closing Hush");
  });
});

describe("the lock summary", () => {
  it("lists every step that ran, in seconds", () => {
    expect(lockSummary({ saveMs: 120, graphMs: 5 }, { waitMs: 900, relatedMs: 3, closeMs: 40 })).toBe(
      "Locked in 1.1 s: saving the open note 0.1 s, graph layout 0.0 s, waiting for background work 0.9 s, related notes index 0.0 s, closing the vault 0.0 s.",
    );
    expect(lockSummary({}, { waitMs: 2500, relatedMs: 0, closeMs: 100 })).toBe(
      "Locked in 2.6 s: waiting for background work 2.5 s, related notes index 0.0 s, closing the vault 0.1 s.",
    );
    expect(lockSummary({}, null)).toBe("");
  });
});
