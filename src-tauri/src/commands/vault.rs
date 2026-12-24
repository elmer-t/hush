//! Vault lifecycle: recent vaults, create/open, lock, auto-lock and passphrase changes.

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use zeroize::Zeroizing;

use std::time::Instant;

use super::opening::{Opened, OpenTimings, StepClock};
use super::{LOCKED_EVENT, LOCKING_EVENT, Result, activity, embeddings, training};
use crate::activity::{Job, count};
use crate::config::Config;
use crate::db::{self, Compacted, OpenStep, Rebuilt, UpgradeStep, Vault, VaultCheck, VaultIcon, VaultSpace};
use crate::session::{self, LockReason, LockStep, LockTimings, Session};

/// Emitted with a [`crate::db::Upgrade`] while opening a vault runs a migration that
/// rebuilds derived data, so the unlock screen can show progress.
pub const VAULT_UPGRADE_EVENT: &str = "vault-upgrade";

/// Emitted with a [`crate::db::CheckProgress`] while `check_vault` runs.
pub const VAULT_CHECK_EVENT: &str = "vault-check";

/// Emitted with a [`crate::db::Upgrade`] (notes indexed) while `rebuild_search_index` runs.
pub const VAULT_REBUILD_EVENT: &str = "vault-rebuild";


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
    clock.step(OpenStep::Starting);
    embeddings::start(app, generation);
    training::start(app, generation);
    training::start_retag(app, generation);
    activity::start(app, generation);
    crate::free_space::start(app, generation);
    // A config write failure must not keep the user out of an unlocked vault.
    let _ = config.update(|c| c.remember(&path));
    Ok(VaultInfo::new(path, icon))
}

/// Payload of [`LOCKING_EVENT`]: why the vault locks, and the step starting now, or the
/// timings once it is done.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockProgress {
    reason: LockReason,
    step: Option<LockStep>,
    timings: Option<LockTimings>,
}

/// Reports lock `reason`'s steps to the frontend.
pub fn report_lock_step(app: &AppHandle, reason: LockReason) -> impl FnMut(LockStep) + '_ {
    move |step| {
        let _ = app.emit(LOCKING_EVENT, LockProgress { reason, step: Some(step), timings: None });
    }
}

/// Tells the frontend the lock is done and how long it took, then that it locked; logs
/// the timings. Nothing is emitted when no vault was open.
pub fn report_locked(app: &AppHandle, reason: LockReason, frontend: &FrontendLockTimings, timings: Option<LockTimings>) {
    log_lock(reason, frontend, timings);
    if let Some(timings) = timings {
        let _ = app.emit(LOCKING_EVENT, LockProgress { reason, step: None, timings: Some(timings) });
        let _ = app.emit(LOCKED_EVENT, reason);
    }
}

/// The steps of a lock the frontend ran before calling the backend (#306), in ms.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendLockTimings {
    /// Saving the open note's pending edits.
    pub save_ms: Option<u64>,
    /// Saving the graph settings.
    pub graph_ms: Option<u64>,
}

/// One line on stderr per lock, with the duration of each step, so a slow lock can be
/// explained (#306). Durations only, no note content.
pub fn log_lock(reason: LockReason, frontend: &FrontendLockTimings, timings: Option<LockTimings>) {
    eprintln!("hush: {}", lock_log_line(reason, frontend, timings));
}

fn lock_log_line(reason: LockReason, frontend: &FrontendLockTimings, timings: Option<LockTimings>) -> String {
    let reason = reason.name();
    let mut steps = Vec::new();
    if let Some(ms) = frontend.save_ms {
        steps.push(format!("saving the open note {ms} ms"));
    }
    if let Some(ms) = frontend.graph_ms {
        steps.push(format!("graph layout {ms} ms"));
    }
    let front = frontend.save_ms.unwrap_or(0) + frontend.graph_ms.unwrap_or(0);
    let Some(t) = timings else {
        return format!("lock ({reason}): no vault was open; {}", steps.join(", "));
    };
    steps.push(format!("waiting for the vault {} ms", t.wait_ms));
    steps.push(format!("related notes index {} ms", t.related_ms));
    steps.push(format!("closing the vault {} ms", t.close_ms));
    format!("locked ({reason}) in {} ms: {}", front + t.total_ms(), steps.join(", "))
}

/// The first thing Lock does, before it saves anything: interrupts a running search
/// (and cancels a waiting one) and cancels a running compaction, so the save and the
/// lock that follow don't queue behind them (#306). Doesn't wait for the vault, but
/// stays off the main thread like every command that touches the session.
#[tauri::command(async)]
pub fn stop_for_lock(session: State<'_, Session>) {
    session.stop_for_lock();
}

/// Locks the vault; `frontend` holds the timings of the steps the frontend ran first.
#[tauri::command(async)]
pub fn lock_vault(app: AppHandle, session: State<'_, Session>, frontend: Option<FrontendLockTimings>) {
    let timings = session.lock_with(&mut report_lock_step(&app, LockReason::Manual));
    report_locked(&app, LockReason::Manual, &frontend.unwrap_or_default(), timings);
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

/// Checks the vault (see [`crate::db::Vault::check`]), reporting each step on
/// [`VAULT_CHECK_EVENT`]. Runs like a compaction (see [`Session::compact`]): it holds
/// the vault, the vault doesn't auto-lock meanwhile, and `stop_vault_task`, locking or
/// quitting stops it.
#[tauri::command]
pub async fn check_vault(app: AppHandle) -> Result<VaultCheck> {
    tauri::async_runtime::spawn_blocking(move || {
        let session = app.state::<Session>();
        Ok(session.compact(|v| {
            v.check(&mut |progress| drop(app.emit(VAULT_CHECK_EVENT, progress)), &|| session.compaction_cancelled())
        })?)
    })
    .await
    .expect("vault check panicked")
}

/// Rebuilds the search index from the notes (see [`crate::db::Vault::rebuild_search_index`]),
/// reporting the notes indexed on [`VAULT_REBUILD_EVENT`]. `None` when it was stopped:
/// the index is then as it was. Runs like a compaction, as `check_vault` does.
#[tauri::command]
pub async fn rebuild_search_index(app: AppHandle) -> Result<Option<Rebuilt>> {
    tauri::async_runtime::spawn_blocking(move || {
        let session = app.state::<Session>();
        Ok(session.compact(|v| {
            v.rebuild_search_index(
                &db::available_space,
                &mut |progress| drop(app.emit(VAULT_REBUILD_EVENT, progress)),
                &|| session.compaction_cancelled(),
            )
        })?)
    })
    .await
    .expect("search index rebuild panicked")
}

/// Stops a running vault check or search index rebuild. Doesn't wait for the vault.
#[tauri::command(async)]
pub fn stop_vault_task(session: State<'_, Session>) {
    session.cancel_compaction();
}

/// Exits after the frontend has saved pending edits; the vault is locked on exit.
/// `frontend` holds the timing of that save, logged with the lock's (#306).
#[tauri::command]
pub fn exit_app(app: AppHandle, frontend: Option<FrontendLockTimings>) {
    if let Some(frontend) = frontend {
        app.state::<ClosingTimings>().set(frontend);
    }
    app.exit(0);
}

/// The frontend's close timings, kept from `exit_app` for the lock on exit to log.
#[derive(Default)]
pub struct ClosingTimings(std::sync::Mutex<Option<FrontendLockTimings>>);

impl ClosingTimings {
    fn set(&self, timings: FrontendLockTimings) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(timings);
    }

    /// The timings `exit_app` got, once; none if it wasn't called.
    pub fn take(&self) -> FrontendLockTimings {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_log_line_names_every_step() {
        let frontend = FrontendLockTimings { save_ms: Some(120), graph_ms: Some(5) };
        let timings = LockTimings { wait_ms: 900, related_ms: 3, close_ms: 40 };
        assert_eq!(
            lock_log_line(LockReason::Manual, &frontend, Some(timings)),
            "locked (manual) in 1068 ms: saving the open note 120 ms, graph layout 5 ms, \
             waiting for the vault 900 ms, related notes index 3 ms, closing the vault 40 ms"
        );
        assert_eq!(
            lock_log_line(LockReason::Idle, &FrontendLockTimings::default(), Some(timings)),
            "locked (idle) in 943 ms: waiting for the vault 900 ms, related notes index 3 ms, closing the vault 40 ms"
        );
    }
}
