//! The unlocked vault, if any, and when it was last used. Held in Tauri state; every
//! vault access goes through [`Session::with_vault`], which also counts as activity,
//! except background work, which uses [`Session::with_vault_quiet`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant, SystemTime};

use crate::db::{self, Vault};
use crate::embed::related::RelatedIndex;

pub const AUTO_LOCK_SETTING: &str = "auto_lock_minutes";
pub const DEFAULT_AUTO_LOCK_MINUTES: u32 = 10;
pub const MAX_AUTO_LOCK_MINUTES: u32 = 24 * 60;
/// How long background work sleeps between checks while a foreground caller waits.
const FOREGROUND_FIRST_PAUSE: Duration = Duration::from_millis(1);

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("vault is locked")]
    Locked,
    #[error("auto-lock must be between 1 and {MAX_AUTO_LOCK_MINUTES} minutes")]
    InvalidAutoLock,
    #[error("the vault is already being compacted")]
    Compacting,
    #[error(transparent)]
    Db(#[from] db::Error),
}

#[derive(Default)]
pub struct Session {
    open: Mutex<Option<Unlocked>>,
    /// Counts unlocks, so a background job started for one unlock never touches the
    /// vault of a later one.
    unlocks: AtomicU64,
    /// The generation of the open vault, 0 while locked. Readable without the mutex.
    current: AtomicU64,
    /// The related-notes index of the open vault, kept apart from the vault so a lookup
    /// never waits for it. Dropped (and zeroed) on lock.
    related: RwLock<Option<RelatedIndex>>,
    /// Numbers searches, so a newer one can cancel an older one (see [`Session::search`]).
    searches: AtomicU64,
    /// Interrupts the open vault's connection; `Some` only while a search runs on it,
    /// so an interrupt can never hit a save or the background jobs.
    running_search: Mutex<Option<rusqlite::InterruptHandle>>,
    /// Imports writing to the vault right now (see [`Session::begin_import`]).
    imports: AtomicUsize,
    /// Set while [`Session::compact`] runs.
    compacting: AtomicBool,
    /// Interrupts the compaction running on the open vault, for [`Session::cancel_compaction`].
    running_compaction: Mutex<Option<rusqlite::InterruptHandle>>,
    /// Set by [`Session::cancel_compaction`] until the next [`Session::compact`] starts:
    /// an interrupt only stops a statement that is running, so work done in batches
    /// asks this between them (see [`Session::compaction_cancelled`]).
    compaction_cancelled: AtomicBool,
    /// Foreground callers (the UI's commands) waiting for the vault right now. `Mutex`
    /// is not fair: a background job that releases the vault and takes it again a
    /// moment later can keep a waiting command out for as long as it keeps going, so
    /// background work waits until this is 0 (see [`Session::background_guard`]).
    foreground_waiting: AtomicUsize,
    /// What the background jobs are doing, for the Activity panel. Cleared on lock.
    activity: crate::activity::Activity,
    /// When the open vault was last used and its auto-lock period; `None` while locked.
    /// Kept apart from the vault so auto-lock can tell the vault is idle without waiting
    /// for it, and announce the lock before it waits (#306). Never held while waiting
    /// for `open`.
    clock: Mutex<Option<Clock>>,
}

#[derive(Clone, Copy)]
struct Clock {
    activity: Activity,
    auto_lock: Duration,
}

/// A step of locking the vault, reported as it starts (#306) so the frontend can say
/// what the lock waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LockStep {
    /// Auto-lock found the vault idle and is about to lock it.
    Start,
    /// A search was running; it is being interrupted.
    StopSearch,
    /// Waiting for whoever holds the vault (a background page, a save).
    Wait,
    /// Closing the vault (checkpoint, wiping the key).
    Close,
}

/// Why the vault locks: the Lock button or Ctrl+L, auto-lock, or the app closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LockReason {
    Manual,
    Idle,
    Close,
}

impl LockReason {
    /// As the frontend and the log name it.
    pub fn name(self) -> &'static str {
        match self {
            LockReason::Manual => "manual",
            LockReason::Idle => "idle",
            LockReason::Close => "close",
        }
    }
}

/// How long each backend step of a lock took, for the log (#306). No note content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockTimings {
    /// Waiting for the vault mutex.
    pub wait_ms: u64,
    /// Dropping (and zeroing) the related-notes index.
    pub related_ms: u64,
    /// `Vault::close`.
    pub close_ms: u64,
}

impl LockTimings {
    /// All backend steps together.
    pub fn total_ms(&self) -> u64 {
        self.wait_ms + self.related_ms + self.close_ms
    }
}

fn millis(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

/// Held while an import writes notes; see [`Session::begin_import`].
pub struct ImportRunning<'a>(&'a Session);

impl Drop for ImportRunning<'_> {
    fn drop(&mut self) {
        self.0.imports.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Unlocked {
    vault: Vault,
    path: PathBuf,
    generation: u64,
}

/// Last activity on both clocks: `Instant` may stop while the machine sleeps, and the
/// wall clock can be changed, so idle time is the larger of the two.
#[derive(Clone, Copy)]
struct Activity {
    instant: Instant,
    wall: SystemTime,
}

impl Activity {
    fn now() -> Self {
        Self { instant: Instant::now(), wall: SystemTime::now() }
    }

    fn idle_at(&self, now: Activity) -> Duration {
        let wall = now.wall.duration_since(self.wall).unwrap_or_default();
        now.instant.saturating_duration_since(self.instant).max(wall)
    }
}

impl Session {
    /// Makes `vault` the open vault, locking any vault that was open before. Notes past
    /// the trash retention period are deleted first, then the images no note names (#323). Returns the unlock's generation,
    /// for [`Session::with_vault_quiet`].
    pub fn unlock(&self, mut vault: Vault, path: PathBuf) -> Result<u64, SessionError> {
        vault.purge_trash()?;
        // After the purge: a note it deleted may have been the last to name an image. A
        // failure here must not keep the vault shut; the next unlock tries again.
        let _ = vault.remove_unused_images();
        let minutes = match vault.setting(AUTO_LOCK_SETTING)? {
            Some(v) => v.parse().ok().filter(|m| valid_minutes(*m)).unwrap_or(DEFAULT_AUTO_LOCK_MINUTES),
            None => DEFAULT_AUTO_LOCK_MINUTES,
        };
        let mut guard = self.guard();
        let generation = self.unlocks.fetch_add(1, Ordering::SeqCst) + 1;
        let previous = guard.replace(Unlocked { vault, path, generation });
        *self.clock() = Some(Clock { activity: Activity::now(), auto_lock: minutes_to_duration(minutes) });
        self.current.store(generation, Ordering::SeqCst);
        drop(guard);
        self.drop_related_index();
        self.activity.clear(generation);
        if let Some(previous) = previous {
            let _ = previous.vault.close();
        }
        Ok(generation)
    }

    /// Closes the open vault. Returns whether one was open.
    pub fn lock(&self) -> bool {
        self.lock_with(&mut |_| {}).is_some()
    }

    /// Closes the open vault, reporting each step to `step` as it starts. A running
    /// search is interrupted and a running compaction cancelled first, so the lock
    /// doesn't wait for them (#306). Returns the timings, `None` if no vault was open
    /// (then nothing is reported).
    pub fn lock_with(&self, step: &mut dyn FnMut(LockStep)) -> Option<LockTimings> {
        if self.generation() == 0 {
            return None;
        }
        if self.stop_for_lock() {
            step(LockStep::StopSearch);
        }
        let (mut guard, wait_ms) = self.wait_for_lock(step);
        let unlocked = guard.take()?;
        Some(self.close(guard, unlocked, wait_ms, step))
    }

    /// The first step of locking or closing, before anything queues for the vault behind
    /// a search or a compaction: interrupts a running search (and cancels a waiting one)
    /// and cancels a running compaction. Doesn't wait for the vault. Returns whether a
    /// search was running.
    pub fn stop_for_lock(&self) -> bool {
        self.cancel_compaction();
        self.stop_search()
    }

    /// Interrupts a running search and cancels a waiting one. Returns whether one ran.
    fn stop_search(&self) -> bool {
        let running = self.search_running();
        self.begin_search();
        running
    }

    /// Waits for the vault on behalf of a lock, reporting [`LockStep::Wait`] first.
    /// Returns the guard and how long it waited.
    fn wait_for_lock(&self, step: &mut dyn FnMut(LockStep)) -> (MutexGuard<'_, Option<Unlocked>>, u64) {
        step(LockStep::Wait);
        let waited = Instant::now();
        let guard = self.guard();
        (guard, millis(waited))
    }

    /// Locks the vault if it has been idle for its auto-lock period. Reports
    /// [`LockStep::Start`] before it waits for the vault, so the frontend hides the notes
    /// first. Once announced it goes through: activity while it waits (a key press on the
    /// hidden window) doesn't bring the notes back. Never during a compaction, which
    /// counts as activity, and it doesn't cancel one. Returns the timings if it locked.
    pub fn lock_if_idle(&self, step: &mut dyn FnMut(LockStep)) -> Option<LockTimings> {
        self.lock_if_idle_at(Activity::now(), step)
    }

    fn lock_if_idle_at(&self, now: Activity, step: &mut dyn FnMut(LockStep)) -> Option<LockTimings> {
        if self.compacting() || !self.idle_at(now) {
            return None;
        }
        step(LockStep::Start);
        if self.stop_search() {
            step(LockStep::StopSearch);
        }
        let (mut guard, wait_ms) = self.wait_for_lock(step);
        // Locked meanwhile by Lock or a close, which reported their own steps.
        let unlocked = guard.take()?;
        Some(self.close(guard, unlocked, wait_ms, step))
    }

    /// Whether the open vault has been idle for its auto-lock period at `now`.
    fn idle_at(&self, now: Activity) -> bool {
        self.clock().is_some_and(|c| c.activity.idle_at(now) >= c.auto_lock)
    }

    /// The end of every lock: called with the vault taken out of `guard`.
    fn close(
        &self,
        guard: MutexGuard<'_, Option<Unlocked>>,
        unlocked: Unlocked,
        wait_ms: u64,
        step: &mut dyn FnMut(LockStep),
    ) -> LockTimings {
        self.current.store(0, Ordering::SeqCst);
        *self.clock() = None;
        drop(guard);
        let started = Instant::now();
        self.drop_related_index();
        let related_ms = millis(started);
        self.activity.clear(0);
        step(LockStep::Close);
        let started = Instant::now();
        // On failure the connection is dropped, which closes it all the same.
        let _ = unlocked.vault.close();
        LockTimings { wait_ms, related_ms, close_ms: millis(started) }
    }

    fn clock(&self) -> MutexGuard<'_, Option<Clock>> {
        self.clock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts as activity now, postponing auto-lock.
    fn mark_active(&self) {
        if let Some(c) = self.clock().as_mut() {
            c.activity = Activity::now();
        }
    }

    /// Called after `current` changed, so a job of the old unlock can't put its index
    /// back (see [`Session::update_related_index`]). The buffers zero themselves on drop.
    fn drop_related_index(&self) {
        *self.related.write().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The related-notes index of the open vault; `None` while locked or until the
    /// embedding job first builds it.
    pub fn related_index(&self) -> RwLockReadGuard<'_, Option<RelatedIndex>> {
        self.related.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes the related-notes index, unless the vault of unlock `generation` is no
    /// longer open (then returns `None`). Checked under the index lock, which lock and
    /// unlock take after changing the generation, so a stale job can't write.
    pub fn update_related_index<T>(
        &self,
        generation: u64,
        f: impl FnOnce(&mut Option<RelatedIndex>) -> T,
    ) -> Option<T> {
        let mut index = self.related.write().unwrap_or_else(|e| e.into_inner());
        if generation == 0 || !self.is_open(generation) {
            return None;
        }
        Some(f(&mut index))
    }

    /// What the background jobs are doing; jobs report through
    /// [`crate::activity::Activity::reporter`] with their unlock's generation.
    pub fn activity(&self) -> &crate::activity::Activity {
        &self.activity
    }

    /// The generation of the open vault, 0 while locked.
    pub fn generation(&self) -> u64 {
        self.current.load(Ordering::SeqCst)
    }

    /// Reports user activity. Doesn't wait for the vault, which a compaction or a long
    /// search can hold.
    pub fn touch(&self) {
        self.mark_active();
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.guard().as_ref().map(|u| u.path.clone())
    }

    pub fn with_vault<T>(&self, f: impl FnOnce(&mut Vault) -> db::Result<T>) -> Result<T, SessionError> {
        let mut guard = self.guard();
        let unlocked = guard.as_mut().ok_or(SessionError::Locked)?;
        self.mark_active();
        Ok(f(&mut unlocked.vault)?)
    }

    /// Runs search `f` on the vault, cancelling any older search still running or
    /// waiting for the vault: a search is only worth finishing while it is the newest.
    /// A running one is interrupted mid-statement, and `f` gets a `stop` check to ask
    /// between statements. Returns `None` when a newer search cancelled this one (or
    /// `f` returned `None` because `stop` said so); that is not an error.
    pub fn search<T>(
        &self,
        f: impl FnOnce(&mut Vault, &dyn Fn() -> bool) -> db::Result<Option<T>>,
    ) -> Result<Option<T>, SessionError> {
        let ticket = self.begin_search();
        self.run_search(ticket, f)
    }

    /// Starts a search that does work before it needs the vault (a meaning search
    /// embeds its query first): cancels any older search, as [`Session::search`] does,
    /// and returns the ticket for [`Session::run_search`] and [`Session::search_is_current`].
    pub fn begin_search(&self) -> u64 {
        let ticket = self.searches.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(handle) = self.running_search.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            handle.interrupt();
        }
        ticket
    }

    /// Whether search `ticket` is still the newest.
    pub fn search_is_current(&self, ticket: u64) -> bool {
        self.searches.load(Ordering::SeqCst) == ticket
    }

    /// Runs part `f` of search `ticket` on the vault, as [`Session::search`] does; `None`
    /// once a newer search started.
    pub fn run_search<T>(
        &self,
        ticket: u64,
        f: impl FnOnce(&mut Vault, &dyn Fn() -> bool) -> db::Result<Option<T>>,
    ) -> Result<Option<T>, SessionError> {
        let result = self.with_vault(|v| {
            if !self.search_is_current(ticket) {
                return Ok(None);
            }
            *self.running_search.lock().unwrap_or_else(|e| e.into_inner()) = Some(v.interrupt_handle());
            let stop = || !self.search_is_current(ticket);
            let result = f(v, &stop);
            // Cleared before the vault is released, so the next user of the connection
            // can't be interrupted.
            *self.running_search.lock().unwrap_or_else(|e| e.into_inner()) = None;
            result
        });
        match result {
            Err(SessionError::Db(db::Error::Sql(e))) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) => {
                Ok(None)
            }
            other => other,
        }
    }

    /// Marks an import as running until the returned guard drops, however the import
    /// ends. The background jobs (embedding, tag training) don't start work meanwhile
    /// and the embedding job stops between batches: the notes they would work on are
    /// still arriving, and they would compete with the import for the cores and the
    /// vault. The embedding queue keeps filling, so nothing is missed.
    pub fn begin_import(&self) -> ImportRunning<'_> {
        self.imports.fetch_add(1, Ordering::SeqCst);
        ImportRunning(self)
    }

    /// Whether an import is running (see [`Session::begin_import`]).
    pub fn import_running(&self) -> bool {
        self.imports.load(Ordering::SeqCst) > 0
    }

    /// Why the background jobs should not start work now, if they shouldn't: an import
    /// is running, or the vault is being compacted. They check between batches.
    pub fn pause_reason(&self) -> Option<&'static str> {
        if self.import_running() {
            Some("import running")
        } else if self.compacting() {
            Some("compacting the vault")
        } else {
            None
        }
    }

    /// Whether [`Session::compact`] is running.
    pub fn compacting(&self) -> bool {
        self.compacting.load(Ordering::SeqCst)
    }

    /// Runs compaction `f` on the vault. It holds the vault for as long as it takes
    /// (minutes on a large vault), so meanwhile:
    /// - the background jobs pause (see [`Session::pause_reason`]) and wait for it;
    /// - auto-lock waits for it, and finds the vault in use when it ends: it counts as
    ///   activity from start to end, so the vault never locks in the middle or the
    ///   moment it finishes;
    /// - [`Session::touch`] returns at once instead of waiting.
    ///
    /// Only one runs at a time; a second fails with [`SessionError::Compacting`].
    pub fn compact<T>(&self, f: impl FnOnce(&mut Vault) -> db::Result<T>) -> Result<T, SessionError> {
        if self.compacting.swap(true, Ordering::SeqCst) {
            return Err(SessionError::Compacting);
        }
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done(&self.compacting);
        self.compaction_cancelled.store(false, Ordering::SeqCst);
        let mut guard = self.guard();
        let unlocked = guard.as_mut().ok_or(SessionError::Locked)?;
        self.mark_active();
        *self.running_compaction.lock().unwrap_or_else(|e| e.into_inner()) = Some(unlocked.vault.interrupt_handle());
        let result = f(&mut unlocked.vault);
        *self.running_compaction.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.mark_active();
        Ok(result?)
    }

    /// Whether the running [`Session::compact`] was asked to stop. A vault check and a
    /// search index rebuild run through it too and ask this between batches.
    pub fn compaction_cancelled(&self) -> bool {
        self.compaction_cancelled.load(Ordering::SeqCst)
    }

    /// Stops a running compaction; the vault stays as it was before it started. For
    /// quitting the app, which shouldn't wait minutes for it. Auto-lock never does this.
    pub fn cancel_compaction(&self) {
        self.compaction_cancelled.store(true, Ordering::SeqCst);
        if let Some(handle) = self.running_compaction.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            handle.interrupt();
        }
    }

    /// Whether a foreground caller (a command such as a save) is waiting for the vault.
    pub fn foreground_waiting(&self) -> bool {
        self.foreground_waiting.load(Ordering::SeqCst) > 0
    }

    /// Whether a search is running on the vault right now.
    pub fn search_running(&self) -> bool {
        self.running_search.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Like [`Session::with_vault`], but for background work: it does not count as
    /// activity, so it never postpones auto-lock, and it fails with
    /// [`SessionError::Locked`] unless the vault of unlock `generation` is still open.
    pub fn with_vault_quiet<T>(
        &self,
        generation: u64,
        f: impl FnOnce(&mut Vault) -> db::Result<T>,
    ) -> Result<T, SessionError> {
        let mut guard = self.background_guard(generation);
        match guard.as_mut() {
            Some(unlocked) if unlocked.generation == generation => Ok(f(&mut unlocked.vault)?),
            _ => Err(SessionError::Locked),
        }
    }

    /// Whether the vault of unlock `generation` is still open. Doesn't wait for the vault.
    pub fn is_open(&self, generation: u64) -> bool {
        self.current.load(Ordering::SeqCst) == generation
    }

    /// How long the vault has been idle; `None` while locked.
    pub fn idle_for(&self) -> Option<Duration> {
        self.clock().map(|c| c.activity.idle_at(Activity::now()))
    }

    pub fn auto_lock_minutes(&self) -> Result<u32, SessionError> {
        let clock = self.clock().ok_or(SessionError::Locked)?;
        Ok((clock.auto_lock.as_secs() / 60) as u32)
    }

    pub fn set_auto_lock_minutes(&self, minutes: u32) -> Result<(), SessionError> {
        if !valid_minutes(minutes) {
            return Err(SessionError::InvalidAutoLock);
        }
        let mut guard = self.guard();
        let unlocked = guard.as_mut().ok_or(SessionError::Locked)?;
        unlocked.vault.set_setting(AUTO_LOCK_SETTING, &minutes.to_string())?;
        if let Some(c) = self.clock().as_mut() {
            c.auto_lock = minutes_to_duration(minutes);
            c.activity = Activity::now();
        }
        Ok(())
    }

    /// The vault for a foreground caller: counted in `foreground_waiting` while it
    /// waits, so background work steps aside.
    fn guard(&self) -> MutexGuard<'_, Option<Unlocked>> {
        self.foreground_waiting.fetch_add(1, Ordering::SeqCst);
        let guard = self.open.lock().unwrap_or_else(|e| e.into_inner());
        self.foreground_waiting.fetch_sub(1, Ordering::SeqCst);
        guard
    }

    /// The vault for background work of unlock `generation`: first lets every
    /// foreground caller that is waiting have it. Stops waiting once that unlock is
    /// over, so a job of a locked vault finds out at once.
    fn background_guard(&self, generation: u64) -> MutexGuard<'_, Option<Unlocked>> {
        while self.foreground_waiting.load(Ordering::SeqCst) > 0 && self.is_open(generation) {
            std::thread::sleep(FOREGROUND_FIRST_PAUSE);
        }
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The file name of a vault without its extension, for display.
pub fn vault_name(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn valid_minutes(minutes: u32) -> bool {
    (1..=MAX_AUTO_LOCK_MINUTES).contains(&minutes)
}

fn minutes_to_duration(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes) * 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "session test passphrase";

    fn unlocked() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.hush");
        let session = Session::default();
        session.unlock(Vault::create(&path, PASS).unwrap(), path).unwrap();
        (dir, session)
    }

    fn later(minutes: u64) -> Activity {
        let d = Duration::from_secs(minutes * 60);
        let now = Activity::now();
        Activity { instant: now.instant + d, wall: now.wall + d }
    }

    #[test]
    fn defaults_to_ten_minutes_and_locks_when_idle() {
        let (_dir, session) = unlocked();
        assert_eq!(session.auto_lock_minutes().unwrap(), DEFAULT_AUTO_LOCK_MINUTES);
        assert!(!session.lock_if_idle_at(later(9), &mut |_| {}).is_some());
        assert!(session.path().is_some());
        assert!(session.lock_if_idle_at(later(10), &mut |_| {}).is_some());
        assert!(session.path().is_none());
        assert!(matches!(session.with_vault(|_| Ok(())), Err(SessionError::Locked)));
    }

    /// Compacting pauses the background jobs, doesn't make `touch` wait, and holds off
    /// auto-lock until it ends, counting as activity, so it doesn't lock right after.
    #[test]
    fn compacting_holds_off_auto_lock_and_pauses_background_work() {
        let (_dir, session) = unlocked();
        let session = std::sync::Arc::new(session);
        // Idle for an hour already: auto-lock would fire at once.
        idle_for_an_hour(&session);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (finish, finish_rx) = std::sync::mpsc::channel::<()>();
        let compacting = {
            let session = session.clone();
            std::thread::spawn(move || {
                session.compact(|_| {
                    started_tx.send(()).unwrap();
                    finish_rx.recv().unwrap();
                    Ok(7)
                })
            })
        };
        started.recv().unwrap();
        assert!(session.compacting());
        assert_eq!(session.pause_reason(), Some("compacting the vault"));
        session.touch();
        assert!(matches!(session.compact(|_| Ok(())), Err(SessionError::Compacting)));
        // Auto-lock doesn't fire (or announce itself) during a compaction.
        let mut steps = Vec::new();
        assert!(session.lock_if_idle(&mut |s| steps.push(s)).is_none());
        assert!(steps.is_empty(), "{steps:?}");
        finish.send(()).unwrap();
        assert_eq!(compacting.join().unwrap().unwrap(), 7);
        assert!(session.lock_if_idle(&mut |_| {}).is_none(), "compacting counted as activity");
        assert!(session.path().is_some());
        assert!(!session.compacting());
        assert_eq!(session.pause_reason(), None);
    }

    fn idle_for_an_hour(session: &Session) {
        session.clock().as_mut().unwrap().activity = Activity {
            instant: Instant::now().checked_sub(Duration::from_secs(3600)).unwrap_or_else(Instant::now),
            wall: SystemTime::now() - Duration::from_secs(3600),
        };
    }

    /// Holds the vault on another thread until the returned sender is used (or dropped).
    fn hold_vault(session: &std::sync::Arc<Session>) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (held_tx, held) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let session = session.clone();
        let holder = std::thread::spawn(move || {
            let guard = session.open.lock().unwrap();
            held_tx.send(()).unwrap();
            let _ = release_rx.recv();
            drop(guard);
        });
        held.recv().unwrap();
        (release, holder)
    }

    /// A lock that waits for the vault reports the wait before it starts, and its
    /// timings show it (#306).
    #[test]
    fn a_lock_reports_its_steps_and_how_long_it_waited() {
        let (_dir, session) = unlocked();
        let session = std::sync::Arc::new(session);
        let (release, holder) = hold_vault(&session);
        let (steps_tx, steps) = std::sync::mpsc::channel();
        let locking = {
            let session = session.clone();
            std::thread::spawn(move || session.lock_with(&mut |s| steps_tx.send(s).unwrap()))
        };
        assert_eq!(steps.recv().unwrap(), LockStep::Wait, "reported while the vault is still held");
        std::thread::sleep(Duration::from_millis(150));
        release.send(()).unwrap();
        holder.join().unwrap();
        let timings = locking.join().unwrap().unwrap();
        assert_eq!(steps.try_iter().collect::<Vec<_>>(), [LockStep::Close]);
        assert!(timings.wait_ms >= 100, "{timings:?}");
        assert!(session.path().is_none());
        assert!(session.lock_with(&mut |_| {}).is_none(), "nothing left to lock");
    }

    /// Auto-lock announces itself before it waits for the vault, so the frontend can hide
    /// the notes at once.
    #[test]
    fn auto_lock_announces_itself_before_waiting() {
        let (_dir, session) = unlocked();
        let session = std::sync::Arc::new(session);
        idle_for_an_hour(&session);
        let (release, holder) = hold_vault(&session);
        let (steps_tx, steps) = std::sync::mpsc::channel();
        let locking = {
            let session = session.clone();
            std::thread::spawn(move || session.lock_if_idle(&mut |s| steps_tx.send(s).unwrap()))
        };
        assert_eq!(steps.recv().unwrap(), LockStep::Start);
        assert_eq!(steps.recv().unwrap(), LockStep::Wait);
        release.send(()).unwrap();
        holder.join().unwrap();
        assert!(locking.join().unwrap().is_some());
        assert_eq!(steps.try_iter().collect::<Vec<_>>(), [LockStep::Close]);
        assert!(session.path().is_none());
    }

    /// Once announced, auto-lock goes through even if the vault is used while it waits:
    /// the notes are already hidden, and a key press must not bring them back.
    #[test]
    fn an_announced_auto_lock_goes_through() {
        let (_dir, session) = unlocked();
        let session = std::sync::Arc::new(session);
        idle_for_an_hour(&session);
        let (release, holder) = hold_vault(&session);
        let (steps_tx, steps) = std::sync::mpsc::channel();
        let locking = {
            let session = session.clone();
            std::thread::spawn(move || session.lock_if_idle(&mut |s| steps_tx.send(s).unwrap()))
        };
        assert_eq!(steps.recv().unwrap(), LockStep::Start);
        assert_eq!(steps.recv().unwrap(), LockStep::Wait);
        session.touch();
        release.send(()).unwrap();
        holder.join().unwrap();
        assert!(locking.join().unwrap().is_some());
        assert!(session.path().is_none());
    }

    /// Locking a locked vault reports nothing: the frontend would hide a screen that
    /// never reloads.
    #[test]
    fn locking_a_locked_vault_reports_nothing() {
        let session = Session::default();
        let mut steps = Vec::new();
        assert!(session.lock_with(&mut |s| steps.push(s)).is_none());
        assert!(steps.is_empty(), "{steps:?}");
    }

    /// A search running when the vault locks is interrupted: the lock doesn't wait for
    /// it to finish (#306).
    #[test]
    fn locking_interrupts_a_running_search() {
        let (_dir, session) = unlocked();
        let session = std::sync::Arc::new(session);
        let search = {
            let session = session.clone();
            std::thread::spawn(move || {
                session.search(|v, _| {
                    // Minutes of work unless interrupted.
                    let n = v.query_i64(
                        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 5000000000) SELECT count(*) FROM c",
                    )?;
                    Ok(Some(n))
                })
            })
        };
        while !session.search_running() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let started = Instant::now();
        let mut steps = Vec::new();
        let timings = session.lock_with(&mut |s| steps.push(s)).unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        assert_eq!(steps, [LockStep::StopSearch, LockStep::Wait, LockStep::Close]);
        assert!(timings.wait_ms < 5_000, "{timings:?}");
        assert!(matches!(search.join().unwrap(), Ok(None)), "the search was cancelled");
        assert!(session.path().is_none());
    }

    #[test]
    fn compacting_a_locked_vault_fails() {
        let session = Session::default();
        assert!(matches!(session.compact(|_| Ok(())), Err(SessionError::Locked)));
        assert!(!session.compacting());
    }

    #[test]
    fn idle_counts_wall_clock_when_monotonic_clock_stalls() {
        let (_dir, session) = unlocked();
        let now = Activity::now();
        let asleep = Activity { instant: now.instant, wall: now.wall + Duration::from_secs(3600) };
        assert!(session.lock_if_idle_at(asleep, &mut |_| {}).is_some());
    }

    #[test]
    fn auto_lock_setting_is_stored_in_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.hush");
        let session = Session::default();
        session.unlock(Vault::create(&path, PASS).unwrap(), path.clone()).unwrap();
        assert!(matches!(session.set_auto_lock_minutes(0), Err(SessionError::InvalidAutoLock)));
        session.set_auto_lock_minutes(3).unwrap();
        assert!(session.lock());
        assert!(!session.lock());

        session.unlock(Vault::open(&path, PASS).unwrap(), path).unwrap();
        assert_eq!(session.auto_lock_minutes().unwrap(), 3);
        assert!(session.lock_if_idle_at(later(3), &mut |_| {}).is_some());
    }

    #[test]
    fn unlock_purges_expired_trash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.hush");
        let mut vault = Vault::create(&path, PASS).unwrap();
        let old = vault.create_note("", "Old", "").unwrap();
        let recent = vault.create_note("", "Recent", "").unwrap();
        vault.trash_note(old).unwrap();
        vault.trash_note(recent).unwrap();
        vault.backdate_trash(old, i64::from(db::DEFAULT_TRASH_DAYS)).unwrap();
        vault.backdate_trash(recent, i64::from(db::DEFAULT_TRASH_DAYS) - 1).unwrap();

        let session = Session::default();
        session.unlock(vault, path.clone()).unwrap();
        let left: Vec<i64> = session.with_vault(|v| v.trashed_notes()).unwrap().iter().map(|n| n.id).collect();
        assert_eq!(left, [recent]);

        // 0 = never: nothing is purged however old.
        session.with_vault(|v| v.set_trash_days(0)).unwrap();
        session.lock();
        let vault = Vault::open(&path, PASS).unwrap();
        vault.backdate_trash(recent, 10_000).unwrap();
        session.unlock(vault, path).unwrap();
        assert_eq!(session.with_vault(|v| v.trashed_notes()).unwrap().len(), 1);
    }

    /// An image whose last note the purge deletes goes at the same unlock; one that a
    /// trashed note still names stays; and a locked vault stores and gives nothing.
    #[test]
    fn unlock_removes_images_no_note_names() {
        use crate::image::samples::{GIF, JPEG, PNG};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.hush");
        let mut vault = Vault::create(&path, PASS).unwrap();
        for (name, bytes) in [("purged.png", PNG), ("trashed.gif", GIF), ("unused.jpg", JPEG)] {
            vault.store_image(name, bytes).unwrap();
        }
        let purged = vault.create_note("", "Purged", "![[purged.png]]").unwrap();
        let trashed = vault.create_note("", "Trashed", "![[trashed.gif]]").unwrap();
        vault.trash_note(purged).unwrap();
        vault.trash_note(trashed).unwrap();
        vault.backdate_trash(purged, i64::from(db::DEFAULT_TRASH_DAYS)).unwrap();

        let session = Session::default();
        session.unlock(vault, path).unwrap();
        let found = |name: &str| session.with_vault(|v| v.image_bytes(name)).is_ok();
        assert!(!found("purged.png"));
        assert!(!found("unused.jpg"));
        assert!(found("trashed.gif"));
        session.with_vault(|v| v.restore_note(trashed)).unwrap();
        assert_eq!(session.with_vault(|v| v.image_bytes("trashed.gif")).unwrap(), GIF);

        session.lock();
        // `store_image` is what both storing commands end in.
        assert!(matches!(session.with_vault(|v| v.store_image("a.png", PNG)), Err(SessionError::Locked)));
        assert!(matches!(session.with_vault(|v| v.image_info("trashed.gif")), Err(SessionError::Locked)));
        assert!(matches!(session.with_vault(|v| v.image_bytes("trashed.gif")), Err(SessionError::Locked)));
    }
}
