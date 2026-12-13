//! Returning free pages to the disk after unlock (#305). Once a vault has been compacted
//! (`auto_vacuum = INCREMENTAL`), pages freed by deletes, full-text index merges and
//! saves can be given back without a rewrite. Unlock used to do that for every free page
//! before the vault opened; this job does it afterwards, a step at a time, through
//! [`Session::with_vault_quiet`], so the user never waits for it.

use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::activity::{Job, count, duration_text};
use crate::db::byte_text;
use crate::embed::job::sleep_while_open;
use crate::session::{Session, SessionError};

/// Pages returned per step: 8 MB at the 4 kB page size, a short hold of the vault.
pub const STEP_PAGES: u32 = 2_000;

/// Returns the vault's free pages to the disk in the background (#305); unlock only
/// deletes. It stops by itself when the vault locks.
pub fn start(app: &AppHandle, generation: u64) {
    let app = app.clone();
    std::thread::spawn(move || {
        let session = app.state::<Session>();
        // After the first note and the workspace's first reads, which the disk serves first.
        if !sleep_while_open(&session, generation, FREE_SPACE_DELAY) {
            return;
        }
        let result = run(&session, generation, STEP_PAGES, FREE_SPACE_POLL, || {});
        match result {
            Ok(_) | Err(SessionError::Locked) => {}
            // Not fatal: the pages stay free inside the file and go back next unlock.
            Err(e) => {
                eprintln!("hush: returning free space failed: {e}");
                session.activity().reporter(generation).fail(Job::FreeSpace, e.to_string());
            }
        }
    });
}

/// How long after unlock the free-space job starts.
const FREE_SPACE_DELAY: Duration = Duration::from_secs(5);

/// How often the free-space job checks whether an import or compaction has ended.
const FREE_SPACE_POLL: Duration = Duration::from_secs(1);

/// What a finished run gave back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GaveBack {
    pub pages: u64,
    pub bytes: u64,
}

/// Gives back the free pages of unlock `generation` in steps of `step` pages, then
/// checkpoints the `-wal` file so the vault file shrinks. Waits while an import or a
/// compaction runs (see [`Session::pause_reason`]), checking every `poll`. Calls
/// `between` after each step. Returns `None` when there was nothing to give back, and
/// [`SessionError::Locked`] when the vault locked part way: it stops between steps, and
/// the pages left go back after the next unlock.
pub fn run(
    session: &Session,
    generation: u64,
    step: u32,
    poll: Duration,
    mut between: impl FnMut(),
) -> Result<Option<GaveBack>, SessionError> {
    let activity = session.activity().reporter(generation);
    let mut total = session.with_vault_quiet(generation, |v| v.free_pages_to_give_back())?;
    if total == 0 {
        return Ok(None);
    }
    let page_size = session.with_vault_quiet(generation, |v| v.page_size())?;
    let started = Instant::now();
    activity.start(Job::FreeSpace, format!("returning {} of free space to the disk", byte_text(total * page_size)));
    loop {
        if let Some(reason) = session.pause_reason() {
            activity.pause(Job::FreeSpace, reason);
            if !sleep_while_open(session, generation, poll) {
                return Err(SessionError::Locked);
            }
            continue;
        }
        if !session.is_open(generation) {
            return Err(SessionError::Locked);
        }
        let left = session.with_vault_quiet(generation, |v| v.give_back_free_pages_step(step))?;
        // Deletes meanwhile can free more pages than there were.
        total = total.max(left);
        let done = total - left;
        if left == 0 {
            break;
        }
        activity.progress(
            Job::FreeSpace,
            format!("returning free space to the disk, {} of {} pages", count(done), count(total)),
            done,
            Some(total),
        );
        between();
    }
    session.with_vault_quiet(generation, |v| v.truncate_wal())?;
    let gave_back = GaveBack { pages: total, bytes: total * page_size };
    activity.finish(
        Job::FreeSpace,
        format!("returned {} of free space to the disk in {}", byte_text(gave_back.bytes), duration_text(started.elapsed())),
    );
    Ok(Some(gave_back))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Vault;

    const PASS: &str = "free space test passphrase";

    fn file_size(path: &std::path::Path) -> u64 {
        std::fs::metadata(path).unwrap().len()
    }

    /// A compacted vault with about 60 notes' worth of trashed pages past the trash
    /// period, so the next unlock's purge frees them.
    fn compacted_with_old_trash() -> (tempfile::TempDir, std::path::PathBuf, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.hush");
        let mut v = Vault::create(&path, PASS).unwrap();
        v.compact(&|_| Ok(u64::MAX)).unwrap();
        for i in 0..60 {
            let id = v.create_note("", &format!("Old {i}"), &format!("{i} ").repeat(10_000)).unwrap();
            v.trash_note(id).unwrap();
            v.backdate_trash(id, i64::from(crate::db::DEFAULT_TRASH_DAYS) + 1).unwrap();
        }
        v.truncate_wal().unwrap();
        (dir, path, v)
    }

    /// Unlock only deletes: the free pages are still there when it returns.
    #[test]
    fn unlock_leaves_the_free_pages_for_later() {
        let (_dir, path, v) = compacted_with_old_trash();
        let session = Session::default();
        session.unlock(v, path).unwrap();
        assert_eq!(session.with_vault(|v| v.trashed_notes()).unwrap().len(), 0, "purged");
        assert!(session.with_vault(|v| v.free_pages_to_give_back()).unwrap() > 100);
    }

    /// After unlock the job gives the pages back and the file shrinks.
    #[test]
    fn the_job_gives_the_free_pages_back() {
        let (_dir, path, v) = compacted_with_old_trash();
        let session = Session::default();
        let generation = session.unlock(v, path.clone()).unwrap();
        session.with_vault(|v| v.truncate_wal()).unwrap();
        let before = file_size(&path);
        let mut steps = 0;
        let gave = run(&session, generation, 50, Duration::from_millis(5), || steps += 1).unwrap().unwrap();
        assert!(gave.pages > 100 && steps >= 2, "{gave:?} in {steps} steps");
        assert_eq!(session.with_vault(|v| v.free_pages_to_give_back()).unwrap(), 0);
        assert!(file_size(&path) < before, "{before} -> {}", file_size(&path));
        assert_eq!(file_size(&path) + gave.bytes, before);
        let status = session.activity().status(Job::FreeSpace);
        assert!(status.last_run.unwrap().summary.starts_with("returned"), "summary");

        // Nothing left: nothing to report.
        assert_eq!(run(&session, generation, 50, Duration::from_millis(5), || {}).unwrap(), None);
    }

    /// Locking during the job stops it after the step that was running.
    #[test]
    fn locking_stops_the_job_between_steps() {
        let (_dir, path, v) = compacted_with_old_trash();
        let session = Session::default();
        let generation = session.unlock(v, path.clone()).unwrap();
        let free = session.with_vault(|v| v.free_pages_to_give_back()).unwrap();
        let result = run(&session, generation, 50, Duration::from_millis(5), || {
            session.lock();
        });
        assert!(matches!(result, Err(SessionError::Locked)), "{result:?}");
        let v = Vault::open(&path, PASS).unwrap();
        assert_eq!(v.free_pages_to_give_back().unwrap(), free - 50, "one step ran");
    }

    /// An import holds the job off; it carries on once the import ends.
    #[test]
    fn an_import_pauses_the_job() {
        let (_dir, path, v) = compacted_with_old_trash();
        let session = std::sync::Arc::new(Session::default());
        let generation = session.unlock(v, path).unwrap();
        let import = session.begin_import();
        let job = {
            let session = session.clone();
            std::thread::spawn(move || run(&session, generation, 50, Duration::from_millis(5), || {}))
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!job.is_finished());
        assert_eq!(session.activity().status(Job::FreeSpace).reason.as_deref(), Some("import running"));
        assert!(session.with_vault(|v| v.free_pages_to_give_back()).unwrap() > 100, "nothing returned yet");
        drop(import);
        assert!(job.join().unwrap().unwrap().is_some());
    }
}
