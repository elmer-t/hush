// Unlock (#307): when the workspace mounts, about fifteen commands start at once and each
// waits for the one vault, in no fixed order, so the last opened note could come last.
// While the gate is held, only the commands that bring up the note (and the ones a user
// action or a lock needs) go to the backend; the rest wait until the note has arrived.

/** Commands that never wait for the gate. */
export const FIRST = new Set([
  "last_opened_note",
  "folders",
  "open_note",
  "save_note",
  "set_note_position",
  "touch",
  "vault_status",
  "vault_shown",
  "stop_for_lock",
  "lock_vault",
  "exit_app",
]);

/** If the note never arrives (a bug, not a slow vault), the rest go anyway after this. */
export const GATE_LIMIT_MS = 30_000;

export class StartupGate {
  private held: Promise<void> | null = null;
  private open: () => void = () => {};
  private limit: ReturnType<typeof setTimeout> | undefined;

  /** Holds every command not in [`FIRST`] until [`release`]. */
  hold() {
    if (this.held) return;
    this.held = new Promise((done) => (this.open = done));
    this.limit = setTimeout(() => this.release(), GATE_LIMIT_MS);
  }

  release() {
    clearTimeout(this.limit);
    this.open();
    this.held = null;
  }

  get holding() {
    return this.held !== null;
  }

  /** Runs `call` for command `cmd` now, or once the gate opens. */
  async run<T>(cmd: string, call: () => Promise<T>): Promise<T> {
    if (this.held && !FIRST.has(cmd)) await this.held;
    return call();
  }
}

/** The page's one gate, used by every command in `api`. */
export const startup = new StartupGate();

/** When the user clicked Unlock and when `open_vault` returned (`performance.now()`), for the open timings. */
export const opening: { clickedAt: number | null; openedAt: number | null } = { clickedAt: null, openedAt: null };

/** What `vault_shown` gets: the frontend's part of opening the vault, in ms. */
export type ShownTimings = { totalMs: number | null; noteMs: number; showMs: number; note: boolean };

/** The timings from the marks of one unlock; `null` when the workspace didn't come from Unlock. */
export function shownTimings(
  marks: { clickedAt: number | null; openedAt: number | null },
  noteAt: number,
  paintAt: number,
  note: boolean,
): ShownTimings | null {
  if (marks.openedAt === null) return null;
  return {
    totalMs: marks.clickedAt === null ? null : Math.round(paintAt - marks.clickedAt),
    noteMs: Math.round(noteAt - marks.openedAt),
    showMs: Math.round(paintAt - noteAt),
    note,
  };
}
