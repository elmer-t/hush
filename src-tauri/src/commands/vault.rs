//! Vault lifecycle: recent vaults, create/open, lock, auto-lock and passphrase changes.

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use zeroize::Zeroizing;

use std::time::Instant;

use super::{LOCKED_EVENT, Result, activity, embeddings, training};
use crate::activity::{Job, count};
use crate::config::Config;
use crate::db::{self, Compacted, OpenStep, UpgradeStep, Vault, VaultIcon, VaultSpace};
use crate::session::{self, Session};

/// Emitted with a [`crate::db::Upgrade`] while opening a vault runs a migration that
/// rebuilds derived data, so the unlock screen can show progress.
pub const VAULT_UPGRADE_EVENT: &str = "vault-upgrade";

/// Emitted with an [`OpenStep`] as each step of opening a vault starts, so the unlock
/// screen can say what it waits for (#307).
pub const VAULT_OPENING_EVENT: &str = "vault-opening";

#[derive(Serialize)]
pub struct VaultInfo {
    path: PathBuf,
    name: String,
    /// Read from the unlocked vault, so the top bar has it on its first render. It is
    /// never part of [`RecentVault`]: nothing of it exists before unlock (#241).
    icon: Option<VaultIcon>,
}

impl VaultInfo {
    fn new(path: PathBuf, icon: Option<VaultIcon>) -> Self {
        let name = session::vault_name(&path);
        Self { path, name, icon }
    }
}

#[derive(Serialize)]
pub struct RecentVault {
    path: PathBuf,
    name: String,
    exists: bool,
}

#[tauri::command]
pub fn recent_vaults(config: State<'_, Config>) -> Vec<RecentVault> {
    config
        .get()
        .recent_vaults
        .iter()
        .map(|p| RecentVault { path: p.clone(), name: session::vault_name(p), exists: p.is_file() })
        .collect()
}

#[tauri::command]
pub fn forget_recent_vault(config: State<'_, Config>, path: PathBuf) -> Result<()> {
    Ok(config.update(|c| c.forget(&path))?)
}

// Opening derives the key with PBKDF2, so these run off the main thread (async).

#[tauri::command]
pub async fn create_vault(
    app: AppHandle,
    session: State<'_, Session>,
    config: State<'_, Config>,
    path: PathBuf,
    passphrase: String,
) -> Result<VaultInfo> {
    let passphrase = Zeroizing::new(passphrase);
    let mut vault = Vault::create(&path, &passphrase)?;
    // Only here, not in `Vault::create`: a vault made by the app starts with the README
    // (#177), one made by a test or a benchmark starts empty.
    vault.add_readme()?;
    unlock(&app, &session, &config, vault, path, &mut StepClock::new(None))
}

#[tauri::command]
pub async fn open_vault(
    app: AppHandle,
    session: State<'_, Session>,
    config: State<'_, Config>,
    path: PathBuf,
    passphrase: String,
) -> Result<VaultInfo> {
    let passphrase = Zeroizing::new(passphrase);
    let started = Instant::now();
    let mut upgraded = None;
    let mut clock = StepClock::new(Some(&app));
    let vault = Vault::open_with_steps(&path, &passphrase, &mut |step| clock.step(step), &mut |progress| {
        upgraded = Some(progress);
        let _ = app.emit(VAULT_UPGRADE_EVENT, progress);
    })?;
    let opened = started.elapsed();
    let info = unlock(&app, &session, &config, vault, path, &mut clock)?;
    // Kept until the workspace reports the first note shown (see `vault_shown`).
    app.state::<OpenTimings>().set(Opened { generation: session.generation(), steps: clock.finish() });
    // The migration ran before the workspace (and its Activity panel) existed: it shows
    // as the last run.
    if let Some(upgrade) = upgraded {
        session.activity().reporter(session.generation()).record(
            Job::Migration,
            opened,
            match upgrade.step {
                // Its total counts indexes, not notes.
                UpgradeStep::ListIndexes => "upgraded the vault, building the note list indexes".to_string(),
                _ => format!("upgraded the vault, rebuilding the search index for {} notes", count(upgrade.total as u64)),
            },
        );
    }
    Ok(info)
}

fn unlock(
    app: &AppHandle,
    session: &Session,
    config: &Config,
    vault: Vault,
    path: PathBuf,
    clock: &mut StepClock<'_>,
) -> Result<VaultInfo> {
    // An icon that can't be read must not keep the user out of the vault.
    let icon = vault.vault_icon().unwrap_or_default();
    clock.step(OpenStep::Trash);
    let generation = session.unlock(vault, path.clone())?;
    clock.step(OpenStep::Start);
    embeddings::start(app, generation);
    training::start(app, generation);
    training::start_retag(app, generation);
    activity::start(app, generation);
    // A config write failure must not keep the user out of an unlocked vault.
    let _ = config.update(|c| c.remember(&path));
    Ok(VaultInfo::new(path, icon))
}

/// Times the steps of opening a vault and tells the frontend as each starts (#307).
struct StepClock<'a> {
    /// `None` when nobody is watching (a vault being created).
    app: Option<&'a AppHandle>,
    current: Option<(OpenStep, Instant)>,
    done: Vec<(OpenStep, std::time::Duration)>,
}

impl<'a> StepClock<'a> {
    fn new(app: Option<&'a AppHandle>) -> Self {
        Self { app, current: None, done: Vec::new() }
    }

    fn step(&mut self, step: OpenStep) {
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

    fn finish(mut self) -> Vec<(OpenStep, std::time::Duration)> {
        self.end();
        self.done
    }
}

/// The step timings of the last unlock, kept for [`vault_shown`].
struct Opened {
    generation: u64,
    steps: Vec<(OpenStep, std::time::Duration)>,
}

#[derive(Default)]
pub struct OpenTimings(std::sync::Mutex<Option<Opened>>);

impl OpenTimings {
    fn set(&self, opened: Opened) {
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
/// the vault took, step by step, as the last run of [`Job::Open`] in the Activity panel,
/// and on stderr. Durations only, no note content. Once per unlock.
#[tauri::command(async)]
pub fn vault_shown(app: AppHandle, session: State<'_, Session>, timings: ShownTimings) {
    let Some(opened) = app.state::<OpenTimings>().take() else { return };
    let generation = session.generation();
    if opened.generation != generation || generation == 0 {
        return;
    }
    let (summary, total) = open_summary(&opened.steps, &timings);
    eprintln!("hush: {summary}");
    session.activity().reporter(generation).record(Job::Open, total, summary);
}

fn open_summary(steps: &[(OpenStep, std::time::Duration)], shown: &ShownTimings) -> (String, std::time::Duration) {
    use std::time::Duration;
    let name = |s: OpenStep| match s {
        OpenStep::Passphrase => "passphrase",
        OpenStep::Schema => "schema check",
        OpenStep::Trash => "old trash",
        OpenStep::Start => "starting",
    };
    let mut parts: Vec<String> =
        steps.iter().map(|(s, d)| format!("{} {}", name(*s), crate::activity::duration_text(*d))).collect();
    let note = Duration::from_millis(shown.note_ms);
    let show = Duration::from_millis(shown.show_ms);
    if shown.note {
        parts.push(format!("first note {}", crate::activity::duration_text(note)));
        parts.push(format!("showing it {}", crate::activity::duration_text(show)));
    } else {
        parts.push(format!("no note to open {}", crate::activity::duration_text(note + show)));
    }
    let measured = steps.iter().map(|(_, d)| *d).sum::<Duration>() + note + show;
    let total = shown.total_ms.map(Duration::from_millis).unwrap_or(measured).max(measured);
    (format!("opened the vault in {}: {}", crate::activity::duration_text(total), parts.join(", ")), total)
}

#[tauri::command(async)]
pub fn lock_vault(app: AppHandle, session: State<'_, Session>) {
    session.lock();
    let _ = app.emit(LOCKED_EVENT, "manual");
}

#[tauri::command(async)]
pub fn vault_status(session: State<'_, Session>) -> Option<VaultInfo> {
    let path = session.path()?;
    match session.with_vault(|v| v.vault_icon()) {
        // Locked between the two calls: there is no open vault to report.
        Err(crate::session::SessionError::Locked) => None,
        // An icon that can't be read is no icon; the vault is still open.
        icon => Some(VaultInfo::new(path, icon.unwrap_or_default())),
    }
}

/// The open vault's icon; fails while locked.
#[tauri::command(async)]
pub fn vault_icon(session: State<'_, Session>) -> Result<Option<VaultIcon>> {
    Ok(session.with_vault(|v| v.vault_icon())?)
}

/// Sets the open vault's icon, `None` removes it. It is written to the vault only.
#[tauri::command(async)]
pub fn set_vault_icon(session: State<'_, Session>, icon: Option<VaultIcon>) -> Result<()> {
    Ok(session.with_vault(|v| v.set_vault_icon(icon.as_ref()))?)
}

/// Reports user activity, postponing auto-lock.
#[tauri::command(async)]
pub fn touch(session: State<'_, Session>) {
    session.touch();
}

#[tauri::command(async)]
pub fn auto_lock_minutes(session: State<'_, Session>) -> Result<u32> {
    Ok(session.auto_lock_minutes()?)
}

#[tauri::command(async)]
pub fn set_auto_lock_minutes(session: State<'_, Session>, minutes: u32) -> Result<()> {
    Ok(session.set_auto_lock_minutes(minutes)?)
}

/// The memory-wiping choice for this machine: what is saved, and what this process
/// started with. They differ until Hush is restarted.
#[derive(Serialize)]
pub struct MemorySecurity {
    on: bool,
    active: bool,
}

#[tauri::command]
pub fn memory_security(config: State<'_, Config>) -> MemorySecurity {
    MemorySecurity { on: config.get().memory_security, active: db::memory_security() }
}

/// Saves the choice; it takes effect on the next start (see [`db::set_memory_security`]).
#[tauri::command]
pub fn set_memory_security(config: State<'_, Config>, on: bool) -> Result<MemorySecurity> {
    config.update(|c| c.memory_security = on)?;
    Ok(MemorySecurity { on, active: db::memory_security() })
}

#[tauri::command]
pub async fn change_passphrase(session: State<'_, Session>, current: String, new: String) -> Result<()> {
    let current = Zeroizing::new(current);
    let new = Zeroizing::new(new);
    Ok(session.with_vault(|v| {
        v.verify_passphrase(&current)?;
        v.change_passphrase(&new)
    })?)
}

/// The vault file's size and how much compacting would give back, for Settings.
#[tauri::command(async)]
pub fn vault_space(session: State<'_, Session>) -> Result<VaultSpace> {
    Ok(session.with_vault(|v| v.space())?)
}

/// Compacts the vault (see [`crate::db::Vault::compact`] and [`Session::compact`]). Runs
/// on a blocking thread: it holds the vault for minutes on a large vault.
#[tauri::command]
pub async fn compact_vault(app: AppHandle) -> Result<Compacted> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app.state::<Session>().compact(|v| v.compact(&db::available_space))?)
    })
    .await
    .expect("compaction panicked")
}

#[cfg(test)]
mod open_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_open_summary_names_every_step() {
        let steps = [
            (OpenStep::Passphrase, Duration::from_millis(400)),
            (OpenStep::Schema, Duration::from_millis(5)),
            (OpenStep::Trash, Duration::from_millis(3100)),
            (OpenStep::Start, Duration::from_millis(2)),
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

/// Exits after the frontend has saved pending edits; the vault is locked on exit.
#[tauri::command]
pub fn exit_app(app: AppHandle) {
    app.exit(0);
}
