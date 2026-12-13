//! Opening a vault, from Unlock until the first note is shown (#307): each step is
//! reported to the unlock screen as it starts, and the step timings with the frontend's
//! time to the first note are recorded as the last run of [`Job::Open`] in Activity.

use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::activity::{Job, duration_text};
use crate::db::OpenStep;
use crate::session::Session;

/// Emitted with an [`OpenStep`] as each step of opening a vault starts, so the unlock
/// screen can say what it waits for.
pub const VAULT_OPENING_EVENT: &str = "vault-opening";

/// Times the steps of opening a vault and tells the frontend as each starts (#307).
pub(super) struct StepClock<'a> {
    /// `None` when nobody is watching (a vault being created).
    app: Option<&'a AppHandle>,
    current: Option<(OpenStep, Instant)>,
    done: Vec<(OpenStep, Duration)>,
}

impl<'a> StepClock<'a> {
    pub(super) fn new(app: Option<&'a AppHandle>) -> Self {
        Self { app, current: None, done: Vec::new() }
    }

    pub(super) fn step(&mut self, step: OpenStep) {
        self.end();
        if let Some(app) = self.app {
            let _ = app.emit(VAULT_OPENING_EVENT, step);
        }
        self.current = Some((step, Instant::now()));
    }

    fn end(&mut self) {
        if let Some((step, started)) = self.current.take() {
            self.done.push((step, started.elapsed()));
        }
    }

    pub(super) fn finish(mut self) -> Vec<(OpenStep, Duration)> {
        self.end();
        self.done
    }
}

/// The step timings of the last unlock, kept for [`vault_shown`].
pub(super) struct Opened {
    pub(super) generation: u64,
    pub(super) steps: Vec<(OpenStep, Duration)>,
}

/// Holds the step timings of the last unlock until the workspace reports the first note.
#[derive(Default)]
pub struct OpenTimings(std::sync::Mutex<Option<Opened>>);

impl OpenTimings {
    pub(super) fn set(&self, opened: Opened) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(opened);
    }

    fn take(&self) -> Option<Opened> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// What the workspace measured after `open_vault` returned (#307), in ms.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownTimings {
    /// From the Unlock click until the first note was painted; `None` when unknown.
    pub total_ms: Option<u64>,
    /// From `open_vault` returning until `last_opened_note` returned.
    pub note_ms: u64,
    /// From then until the note was painted (or the empty editor, without one).
    pub show_ms: u64,
    /// Whether there was a note to open.
    pub note: bool,
}

/// The workspace has shown the first note (or found none): records how long opening
/// the vault took, step by step, as the last run of [`Job::Open`] in the Activity panel.
/// Durations only, no note content. Once per unlock.
#[tauri::command(async)]
pub fn vault_shown(app: AppHandle, session: State<'_, Session>, timings: ShownTimings) {
    let Some(opened) = app.state::<OpenTimings>().take() else { return };
    let generation = session.generation();
    if opened.generation != generation || generation == 0 {
        return;
    }
    let (summary, total) = open_summary(&opened.steps, &timings);
    session.activity().reporter(generation).record(Job::Open, total, summary);
}

fn open_summary(steps: &[(OpenStep, Duration)], shown: &ShownTimings) -> (String, Duration) {
    use Duration;
    let name = |s: OpenStep| match s {
        OpenStep::Passphrase => "passphrase",
        OpenStep::Schema => "schema check",
        OpenStep::Trash => "old trash",
        OpenStep::Starting => "starting",
    };
    let mut parts: Vec<String> =
        steps.iter().map(|(s, d)| format!("{} {}", name(*s), duration_text(*d))).collect();
    let note = Duration::from_millis(shown.note_ms);
    let show = Duration::from_millis(shown.show_ms);
    if shown.note {
        parts.push(format!("first note {}", duration_text(note)));
        parts.push(format!("showing it {}", duration_text(show)));
    } else {
        parts.push(format!("no note to open {}", duration_text(note + show)));
    }
    let measured = steps.iter().map(|(_, d)| *d).sum::<Duration>() + note + show;
    let total = shown.total_ms.map(Duration::from_millis).unwrap_or(measured).max(measured);
    (format!("opened the vault in {}: {}", duration_text(total), parts.join(", ")), total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Duration;

    #[test]
    fn the_open_summary_names_every_step() {
        let steps = [
            (OpenStep::Passphrase, Duration::from_millis(400)),
            (OpenStep::Schema, Duration::from_millis(5)),
            (OpenStep::Trash, Duration::from_millis(3100)),
            (OpenStep::Starting, Duration::from_millis(2)),
        ];
        let shown = ShownTimings { total_ms: Some(8_300), note_ms: 4_700, show_ms: 80, note: true };
        let (summary, total) = open_summary(&steps, &shown);
        assert_eq!(
            summary,
            "opened the vault in 8.3 s: passphrase 400 ms, schema check 5 ms, old trash 3.1 s, starting 2 ms, first note 4.7 s, showing it 80 ms"
        );
        assert_eq!(total, Duration::from_millis(8_300));
        // Without the click time, the sum; without a note, one step for both.
        let shown = ShownTimings { total_ms: None, note_ms: 100, show_ms: 20, note: false };
        let (summary, total) = open_summary(&steps[..1], &shown);
        assert_eq!(summary, "opened the vault in 520 ms: passphrase 400 ms, no note to open 120 ms");
        assert_eq!(total, Duration::from_millis(520));
    }
}

