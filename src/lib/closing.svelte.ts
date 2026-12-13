// Locking the vault and closing the app (#306). The notes are hidden the moment the user
// asks (Lock, Ctrl+L, auto-lock, closing the window), before anything is awaited; then a
// screen says which step is running until the page reloads (lock) or the app quits (close).
// The workspace stays mounted under it, invisible, so the editor still has a pending edit
// to save.

/** Why the vault locks, as the backend reports it. */
export type LockReason = "manual" | "idle" | "close";

/** A backend step of a lock (`session::LockStep`). */
export type BackendLockStep = "start" | "stopSearch" | "wait" | "close" | "cancelled";

/** How long the backend steps of a lock took (`session::LockTimings`). */
export type LockTimings = { waitMs: number; relatedMs: number; closeMs: number };

/** Payload of `LOCKING_EVENT`: the step starting now, or the timings once done. */
export type LockProgress = { reason: LockReason; step: BackendLockStep | null; timings: LockTimings | null };

/** The steps the closing screen names, frontend and backend. */
export type Step = "stopSearch" | "save" | "graph" | "wait" | "close";

export const STEP_TEXT: Record<Step, string> = {
  stopSearch: "Stopping the search",
  save: "Saving the open note",
  graph: "Saving the graph layout",
  wait: "Waiting for background work",
  close: "Closing the vault",
};

/** The frontend's own steps, in ms, sent with the lock so the backend logs them all. */
export type FrontendTimings = { saveMs?: number; graphMs?: number };

/** `1.3 s`. */
export const seconds = (ms: number) => `${(ms / 1000).toFixed(1)} s`;

/** "Locked in 1.1 s: saving the open note 0.1 s, waiting for background work 0.9 s, …". */
export function lockSummary(frontend: FrontendTimings, backend: LockTimings | null): string {
  if (!backend) return "";
  const parts: [string, number | undefined][] = [
    ["saving the open note", frontend.saveMs],
    ["graph layout", frontend.graphMs],
    ["waiting for background work", backend.waitMs],
    ["related notes index", backend.relatedMs],
    ["closing the vault", backend.closeMs],
  ];
  const total = parts.reduce((sum, [, ms]) => sum + (ms ?? 0), 0);
  const steps = parts.filter(([, ms]) => ms !== undefined).map(([name, ms]) => `${name} ${seconds(ms!)}`);
  return `Locked in ${seconds(total)}: ${steps.join(", ")}.`;
}

export class Closing {
  /** Set from the moment the user asks to lock or close; the notes are hidden while set. */
  kind = $state<"lock" | "close" | null>(null);
  step = $state<Step | null>(null);
  frontend: FrontendTimings = {};
  backend: LockTimings | null = null;
  // Whether auto-lock started it, the only lock that can be taken back.
  private byAutoLock = false;

  constructor(private now: () => number = () => performance.now()) {}

  get hidden() {
    return this.kind !== null;
  }

  get title() {
    return this.kind === "close" ? "Closing Hush" : "Locking the vault";
  }

  get text() {
    return this.step ? STEP_TEXT[this.step] : "";
  }

  /** Hides the notes. Synchronous: call it before awaiting anything. */
  begin(kind: "lock" | "close") {
    // Closing wins over a lock already running: the screen then says the app quits.
    if (this.kind === null || kind === "close") this.kind = kind;
  }

  /** The user asked to lock or close: nothing takes that back. */
  private beginByUser(kind: "lock" | "close") {
    this.byAutoLock = false;
    this.begin(kind);
  }

  /** A backend report (`LOCKING_EVENT`). */
  progress(p: LockProgress) {
    if (p.timings) this.backend = p.timings;
    if (p.step === null) return;
    if (p.step === "cancelled") {
      // Auto-lock announced itself, then found the vault in use: it stays open.
      if (this.byAutoLock && p.reason === "idle") this.cancel();
      return;
    }
    if (this.kind === null && p.reason === "idle") this.byAutoLock = true;
    this.begin(p.reason === "close" ? "close" : "lock");
    if (p.step !== "start") this.step = p.step;
  }

  cancel() {
    this.kind = null;
    this.step = null;
    this.byAutoLock = false;
  }

  /** Lock: hides the notes at once, then stops a search, saves, and locks. */
  async lock(calls: LockCalls) {
    this.beginByUser("lock");
    this.step = "stopSearch";
    await calls.stop();
    await this.run("save", "saveMs", calls.flush);
    await this.run("graph", "graphMs", calls.flushGraph);
    this.step = "wait";
    await calls.lock(this.frontend);
  }

  /** Closing the window: hides the notes at once, saves, then quits (the backend locks on exit). */
  async close(calls: CloseCalls) {
    this.beginByUser("close");
    await this.run("save", "saveMs", calls.flush);
    this.step = "close";
    await calls.exit(this.frontend);
  }

  /** Runs frontend step `step` and records how long it took. */
  async run(step: Step, key: keyof FrontendTimings, work: () => Promise<unknown>) {
    this.step = step;
    const started = this.now();
    await work();
    this.frontend[key] = Math.round(this.now() - started);
  }

  summary() {
    return lockSummary(this.frontend, this.backend);
  }
}

/** The one closing state of the page. */
export const closing = new Closing();

export type LockCalls = {
  /** Interrupts a running search without waiting for the vault (`stop_for_lock`). */
  stop: () => Promise<unknown>;
  /** Saves the open note's pending edits. */
  flush: () => Promise<unknown>;
  flushGraph: () => Promise<unknown>;
  lock: (frontend: FrontendTimings) => Promise<unknown>;
};

export type CloseCalls = {
  flush: () => Promise<unknown>;
  exit: (frontend: FrontendTimings) => Promise<unknown>;
};
