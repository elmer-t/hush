//! Checking a vault and rebuilding its search index (#333).
//!
//! The search index (`notes_fts`) is derived from `notes`. Every note that is created,
//! saved, renamed or deleted writes the index in the same transaction, so an index that
//! can't be read makes those fail, with nothing lost but the edit. [`Vault::check`]
//! tells whether only the index is damaged or the vault file itself;
//! [`Vault::rebuild_search_index`] empties the index and fills it from the notes again.
//! Neither writes a note.

use std::path::Path;
use std::time::Instant;

use rusqlite::params;
use serde::Serialize;

use super::compact::needed_bytes;
use super::schema::fill_fts;
use super::{Error, Result, Upgrade, Vault, run_pragma};

/// Notes read per step of the notes check, between progress reports.
const READ_BATCH: i64 = 2_000;
/// Problems kept per part of a check: enough to see what is wrong. `integrity_check`
/// itself stops at 100.
const MAX_PROBLEMS: usize = 100;

/// The parts of a vault check, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckStep {
    /// Every page of the vault file against its authentication code.
    Pages,
    /// Reading every note's title and text.
    Notes,
    /// SQLite's own check of the tables and indexes, the search index included.
    Structure,
    /// The search index against the notes it was built from.
    SearchIndex,
}

/// How far a check has got. `total` is 0 for a step that can't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CheckProgress {
    pub step: CheckStep,
    pub done: usize,
    pub total: usize,
}

/// What a check concludes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckVerdict {
    /// Nothing wrong was found.
    Healthy,
    /// Only the search index is damaged: rebuilding it repairs the vault.
    SearchIndex,
    /// Pages, notes or tables are damaged: rebuilding the search index is not enough.
    Damaged,
}

/// What a check found, a list of problems per part. A stopped check holds what it
/// found until then and no verdict that the vault is healthy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultCheck {
    pub verdict: CheckVerdict,
    /// Stopped before the end: the parts in `skipped` were not checked.
    pub stopped: bool,
    pub skipped: Vec<CheckStep>,
    /// Notes whose title and text were read.
    pub notes_read: u64,
    pub notes_total: u64,
    pub pages: Vec<String>,
    pub notes: Vec<String>,
    pub structure: Vec<String>,
    pub search_index: Vec<String>,
    pub millis: u64,
}

/// What rebuilding the search index did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rebuilt {
    pub notes: u64,
    pub millis: u64,
}

fn interrupted(e: &rusqlite::Error) -> bool {
    e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
}

fn keep(problems: &mut Vec<String>, problem: String) {
    if problems.len() < MAX_PROBLEMS {
        problems.push(problem);
    }
}

/// The root page an `integrity_check` line is about (`Tree 12 page 34 cell 5: …`).
fn tree_root(line: &str) -> Option<i64> {
    line.strip_prefix("Tree ")?.split(' ').next()?.parse().ok()
}

impl Vault {
    /// Checks the vault, reading all of it: minutes on a large vault. It changes
    /// nothing in the vault (it does copy the `-wal` file into the vault file first,
    /// as closing the vault would, so that the page check sees every page). `stop` is
    /// asked between steps; a statement that is running is stopped through
    /// [`Vault::interrupt_handle`].
    pub fn check(&self, progress: &mut dyn FnMut(CheckProgress), stop: &dyn Fn() -> bool) -> Result<VaultCheck> {
        let started = Instant::now();
        let mut check = VaultCheck {
            verdict: CheckVerdict::Healthy,
            stopped: false,
            skipped: Vec::new(),
            notes_read: 0,
            notes_total: 0,
            pages: Vec::new(),
            notes: Vec::new(),
            structure: Vec::new(),
            search_index: Vec::new(),
            millis: 0,
        };
        let steps = [CheckStep::Pages, CheckStep::Notes, CheckStep::Structure, CheckStep::SearchIndex];
        for (i, step) in steps.iter().enumerate() {
            let ran = if stop() {
                Ok(false)
            } else {
                match step {
                    CheckStep::Pages => self.check_pages(&mut check, progress),
                    CheckStep::Notes => self.check_notes(&mut check, progress, stop),
                    CheckStep::Structure => self.check_structure(&mut check, progress),
                    CheckStep::SearchIndex => self.check_search_index(&mut check, progress),
                }
            };
            match ran {
                Ok(true) => {}
                Ok(false) => {
                    check.stopped = true;
                    check.skipped = steps[i..].to_vec();
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        check.verdict = if !(check.pages.is_empty() && check.notes.is_empty() && check.structure.is_empty()) {
            CheckVerdict::Damaged
        } else if !check.search_index.is_empty() {
            CheckVerdict::SearchIndex
        } else {
            CheckVerdict::Healthy
        };
        check.millis = started.elapsed().as_millis() as u64;
        Ok(check)
    }

    /// Runs a query that lists problems as text rows. `Ok(false)` when it was stopped;
    /// an error of the query itself is a problem too.
    fn problem_rows(&self, sql: &str, problems: &mut Vec<String>) -> Result<bool> {
        let mut read = || -> rusqlite::Result<()> {
            let mut stmt = self.conn.prepare(sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let line: String = row.get(0)?;
                if line != "ok" {
                    keep(problems, line);
                }
            }
            Ok(())
        };
        match read() {
            Ok(()) => Ok(true),
            Err(e) if interrupted(&e) => Ok(false),
            Err(e) => {
                keep(problems, e.to_string());
                Ok(true)
            }
        }
    }

    /// SQLCipher stores an authentication code with every page; this recomputes each
    /// one. It finds changed bytes. It can't find a page that holds an older version of
    /// itself, which the structure check may.
    fn check_pages(&self, check: &mut VaultCheck, progress: &mut dyn FnMut(CheckProgress)) -> Result<bool> {
        progress(CheckProgress { step: CheckStep::Pages, done: 0, total: 0 });
        // The check reads the vault file only, not the `-wal` file beside it.
        let _ = run_pragma(&self.conn, "PRAGMA wal_checkpoint(TRUNCATE)");
        self.problem_rows("PRAGMA cipher_integrity_check", &mut check.pages)
    }

    /// Reads every note's title and text, trashed notes too, a batch at a time.
    fn check_notes(&self, check: &mut VaultCheck, progress: &mut dyn FnMut(CheckProgress), stop: &dyn Fn() -> bool) -> Result<bool> {
        let mut report = |done: u64, total: u64| progress(CheckProgress { step: CheckStep::Notes, done: done as usize, total: total as usize });
        report(0, 0);
        let mut read = |check: &mut VaultCheck| -> rusqlite::Result<bool> {
            check.notes_total = self.conn.query_row("SELECT count(*) FROM notes", [], |r| r.get::<_, i64>(0))? as u64;
            // `length` of a text reads all of it (`octet_length` reads the record header only).
            let mut batch = self.conn.prepare(
                "SELECT count(*), max(id), sum(length(title) + length(body))
                 FROM (SELECT id, title, body FROM notes WHERE id > ?1 ORDER BY id LIMIT ?2)",
            )?;
            let mut after = 0i64;
            loop {
                if stop() {
                    return Ok(false);
                }
                let (count, last): (i64, Option<i64>) = batch.query_row(params![after, READ_BATCH], |r| Ok((r.get(0)?, r.get(1)?)))?;
                let Some(last) = last else { return Ok(true) };
                check.notes_read += count as u64;
                after = last;
                report(check.notes_read, check.notes_total);
            }
        };
        match read(check) {
            Ok(done) => Ok(done),
            Err(e) if interrupted(&e) => Ok(false),
            Err(e) => {
                keep(&mut check.notes, format!("reading stopped after {} notes: {e}", check.notes_read));
                Ok(true)
            }
        }
    }

    /// `PRAGMA integrity_check`, which also asks the search index to check itself.
    /// What it reports about the search index and its tables goes to `search_index`,
    /// the rest to `structure`.
    fn check_structure(&self, check: &mut VaultCheck, progress: &mut dyn FnMut(CheckProgress)) -> Result<bool> {
        progress(CheckProgress { step: CheckStep::Structure, done: 0, total: 0 });
        let mut lines = Vec::new();
        let done = self.problem_rows("PRAGMA integrity_check", &mut lines)?;
        // The tables the search index keeps its data in, by root page.
        let roots: Vec<i64> = self
            .conn
            .prepare("SELECT rootpage FROM sqlite_master WHERE tbl_name LIKE 'notes!_fts!_%' ESCAPE '!' AND rootpage > 0")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        // What it finds in the trees comes as one row of many lines, under a heading.
        for line in lines.iter().flat_map(|row| row.lines()).filter(|line| !line.starts_with("***")) {
            let line = line.to_string();
            let index = line.contains("notes_fts") || tree_root(&line).is_some_and(|root| roots.contains(&root));
            keep(if index { &mut check.search_index } else { &mut check.structure }, line);
        }
        Ok(done)
    }

    /// Compares the search index with the notes: every word of every note is looked for.
    /// Skipped when the index is already known to be damaged.
    fn check_search_index(&self, check: &mut VaultCheck, progress: &mut dyn FnMut(CheckProgress)) -> Result<bool> {
        if !check.search_index.is_empty() {
            return Ok(true);
        }
        progress(CheckProgress { step: CheckStep::SearchIndex, done: 0, total: 0 });
        match self.conn.execute("INSERT INTO notes_fts(notes_fts, rank) VALUES ('integrity-check', 1)", []) {
            Ok(_) => Ok(true),
            Err(e) if interrupted(&e) => Ok(false),
            Err(e) => {
                keep(&mut check.search_index, format!("the search index doesn't match the notes: {e}"));
                Ok(true)
            }
        }
    }

    /// Free disk space [`Vault::rebuild_search_index`] asks for: the size of all note
    /// text plus a margin. The index is a little under half the text; the `-wal` file
    /// holds the emptied pages of the old index and the new one until the end.
    pub fn rebuild_needed_bytes(&self) -> Result<u64> {
        // From the record headers: `octet_length` doesn't load the text.
        let text: i64 =
            self.conn.query_row("SELECT coalesce(sum(octet_length(title) + octet_length(body)), 0) FROM notes", [], |r| r.get(0))?;
        Ok(needed_bytes(text.max(0) as u64))
    }

    /// Empties the search index and fills it from the notes again, in one transaction:
    /// if it fails or is stopped (`None`), the index is left as it was. No note is
    /// written. Checks first that the vault's drive has room, asking `available` how
    /// much is free in the vault's folder. `stop` is asked between batches of notes.
    pub fn rebuild_search_index(
        &mut self,
        available: &dyn Fn(&Path) -> std::io::Result<u64>,
        progress: &mut dyn FnMut(Upgrade),
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Rebuilt>> {
        let started = Instant::now();
        let path = self.conn.path().ok_or(Error::VaultNotFound)?.to_owned();
        let folder = Path::new(&path).parent().unwrap_or(Path::new("."));
        let needed = self.rebuild_needed_bytes()?;
        let free = available(folder).map_err(Error::DiskSpace)?;
        if free < needed {
            return Err(Error::RebuildDiskSpace { needed, available: free });
        }
        let mut notes = 0;
        let mut stopped = false;
        let tx = self.conn.transaction()?;
        let filled = (|| -> Result<()> {
            // Deletes the index's rows without reading them, so it works on an index
            // that can't be read.
            tx.execute("INSERT INTO notes_fts(notes_fts) VALUES ('delete-all')", [])?;
            fill_fts(&tx, &mut |upgrade| {
                notes = upgrade.done as u64;
                progress(upgrade);
            }, &mut || {
                stopped = stopped || stop();
                stopped
            })
        })();
        match filled {
            Ok(()) if !stopped => tx.commit()?,
            Ok(()) => return Ok(None),
            Err(Error::Sql(e)) if interrupted(&e) => return Ok(None),
            Err(e) => return Err(e),
        }
        // The `-wal` file now holds the whole new index; give that space back.
        let _ = run_pragma(&self.conn, "PRAGMA wal_checkpoint(TRUNCATE)");
        Ok(Some(Rebuilt { notes, millis: started.elapsed().as_millis() as u64 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "repair test passphrase";

    fn plenty(_: &Path) -> std::io::Result<u64> {
        Ok(u64::MAX)
    }

    fn never() -> bool {
        false
    }

    /// A vault of `n` notes, each with its own word (`word7`) and a shared one.
    fn filled(n: usize) -> (tempfile::TempDir, std::path::PathBuf, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.hush");
        let mut v = Vault::create(&path, PASS).unwrap();
        for i in 0..n {
            v.create_note("Folder", &format!("Note {i}"), &format!("shared text word{i} {}", "filler ".repeat(40))).unwrap();
        }
        (dir, path, v)
    }

    fn found(v: &Vault, word: &str) -> rusqlite::Result<i64> {
        v.conn.query_row("SELECT count(*) FROM notes_fts WHERE notes_fts MATCH ?1", [word], |r| r.get(0))
    }

    fn bodies(v: &Vault) -> Vec<(i64, String, String)> {
        v.conn
            .prepare("SELECT id, title, body FROM notes ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// Removes the first page of one segment of the index, as in #333: the index then
    /// names a page that isn't there.
    fn lose_an_index_page(v: &Vault) {
        let removed = v
            .conn
            .execute("DELETE FROM notes_fts_data WHERE id = (SELECT min(id) FROM notes_fts_data WHERE id > (1 << 37))", [])
            .unwrap();
        assert_eq!(removed, 1);
    }

    fn check(v: &Vault) -> VaultCheck {
        v.check(&mut |_| {}, &never).unwrap()
    }

    #[test]
    fn a_healthy_vault_passes_every_part() {
        let (_dir, _path, v) = filled(30);
        let mut steps = Vec::new();
        let result = v.check(&mut |p| if steps.last() != Some(&p.step) { steps.push(p.step) }, &never).unwrap();
        assert_eq!(result.verdict, CheckVerdict::Healthy, "{result:?}");
        assert!(!result.stopped);
        // The vault's own README note is one of them.
        assert_eq!(result.notes_read, result.notes_total);
        assert!(result.notes_read >= 30);
        assert_eq!(steps, [CheckStep::Pages, CheckStep::Notes, CheckStep::Structure, CheckStep::SearchIndex]);
    }

    #[test]
    fn a_lost_index_page_fails_search_and_saves_and_is_found_as_index_damage() {
        let (_dir, _path, mut v) = filled(30);
        lose_an_index_page(&v);
        let message = found(&v, "shared").unwrap_err().to_string();
        assert!(message.contains("corruption found reading blob"), "{message}");
        // A save writes the index in the same transaction: it fails and the note stays.
        let id: i64 = v.conn.query_row("SELECT id FROM notes WHERE title = 'Note 7'", [], |r| r.get(0)).unwrap();
        let message = v.update_body(id, "pasted text").unwrap_err().to_string();
        assert!(message.contains("corruption found reading blob"), "{message}");
        let body: String = v.conn.query_row("SELECT body FROM notes WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert!(body.starts_with("shared text word7"), "{body}");

        let result = check(&v);
        assert_eq!(result.verdict, CheckVerdict::SearchIndex, "{result:?}");
        assert!(result.pages.is_empty() && result.notes.is_empty() && result.structure.is_empty(), "{result:?}");
        assert_eq!(result.notes_read, result.notes_total);

        let before = bodies(&v);
        let rebuilt = v.rebuild_search_index(&plenty, &mut |_| {}, &never).unwrap().unwrap();
        assert_eq!(rebuilt.notes as usize, before.len());
        assert_eq!(bodies(&v), before, "no note was changed");
        assert_eq!(found(&v, "shared").unwrap(), 30);
        assert_eq!(found(&v, "word7").unwrap(), 1);
        assert_eq!(check(&v).verdict, CheckVerdict::Healthy);
        // Saving works again and reaches the index.
        v.update_body(id, "pasted afterwards").unwrap();
        assert_eq!(found(&v, "pasted").unwrap(), 1);
        assert_eq!(found(&v, "word7").unwrap(), 0);
    }

    #[test]
    fn an_unreadable_index_structure_is_rebuilt() {
        let (_dir, _path, mut v) = filled(30);
        // Row 10 lists the index's segments.
        v.conn.execute("UPDATE notes_fts_data SET block = x'ffffffffffffffff' WHERE id = 10", []).unwrap();
        // The connection keeps the structure it read; a vault opened later reads the row.
        v.conn.execute_batch("PRAGMA schema_version = 999").ok();
        assert_eq!(check(&v).verdict, CheckVerdict::SearchIndex);
        v.rebuild_search_index(&plenty, &mut |_| {}, &never).unwrap().unwrap();
        assert_eq!(found(&v, "shared").unwrap(), 30);
        assert_eq!(check(&v).verdict, CheckVerdict::Healthy);
    }

    #[test]
    fn an_index_that_misses_notes_is_found_by_the_last_part_only() {
        let (_dir, _path, mut v) = filled(30);
        v.conn.execute("INSERT INTO notes_fts(notes_fts) VALUES ('delete-all')", []).unwrap();
        let result = check(&v);
        assert_eq!(result.verdict, CheckVerdict::SearchIndex, "{result:?}");
        assert!(result.search_index[0].starts_with("the search index doesn't match the notes"), "{result:?}");
        v.rebuild_search_index(&plenty, &mut |_| {}, &never).unwrap().unwrap();
        assert_eq!(check(&v).verdict, CheckVerdict::Healthy);
    }

    #[test]
    fn rebuilding_needs_room_and_leaves_the_index_when_there_is_none() {
        let (_dir, _path, mut v) = filled(30);
        let needed = v.rebuild_needed_bytes().unwrap();
        assert!(needed > 30 * 280, "{needed}");
        let err = v.rebuild_search_index(&|_| Ok(needed - 1), &mut |_| {}, &never).unwrap_err();
        assert!(matches!(err, Error::RebuildDiskSpace { needed: n, available } if n == needed && available == needed - 1), "{err:?}");
        assert_eq!(found(&v, "shared").unwrap(), 30);
        assert!(v.rebuild_search_index(&|_| Ok(needed), &mut |_| {}, &never).unwrap().is_some());
    }

    #[test]
    fn a_stopped_rebuild_leaves_the_index_as_it_was() {
        let (_dir, _path, mut v) = filled(30);
        let stopped = v.rebuild_search_index(&plenty, &mut |_| {}, &|| true).unwrap();
        assert_eq!(stopped, None);
        assert_eq!(found(&v, "shared").unwrap(), 30);
        assert_eq!(check(&v).verdict, CheckVerdict::Healthy);
    }

    #[test]
    fn a_stopped_check_says_what_it_skipped() {
        let (_dir, _path, v) = filled(30);
        let asked = std::cell::Cell::new(0);
        // Stops when the notes part asks, after the pages part.
        let result = v
            .check(&mut |_| {}, &|| {
                asked.set(asked.get() + 1);
                asked.get() > 2
            })
            .unwrap();
        assert!(result.stopped);
        assert_eq!(result.skipped, [CheckStep::Notes, CheckStep::Structure, CheckStep::SearchIndex]);
        assert_eq!(result.notes_read, 0);
    }

    #[test]
    fn changed_bytes_in_the_vault_file_are_found_as_vault_damage() {
        use std::io::{Read, Seek, SeekFrom, Write};
        let (_dir, path, v) = filled(200);
        let page = v.page_size().unwrap();
        v.close().unwrap();
        // The middle of the file: a page of note text or of the index, not the header.
        let mut file = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
        let pages = file.metadata().unwrap().len() / page;
        let at = (pages / 2) * page + 100;
        let mut bytes = [0u8; 16];
        file.seek(SeekFrom::Start(at)).unwrap();
        file.read_exact(&mut bytes).unwrap();
        for b in &mut bytes {
            *b ^= 0xff;
        }
        file.seek(SeekFrom::Start(at)).unwrap();
        file.write_all(&bytes).unwrap();
        drop(file);

        let v = Vault::open(&path, PASS).unwrap();
        let result = check(&v);
        assert_eq!(result.verdict, CheckVerdict::Damaged, "{result:?}");
        assert_eq!(result.pages.len(), 1, "{result:?}");
    }

    /// Benchmark, not a check: how long a check and a rebuild take on a generated vault with a damaged index (`HUSH_REPAIR_NOTES`
    /// notes of 400 words, default 10,000).
    /// `cargo test --release --lib check_and_rebuild_time -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark; run by hand"]
    fn check_and_rebuild_time() {
        use crate::db::NewNote;
        let notes: usize = std::env::var("HUSH_REPAIR_NOTES").ok().and_then(|n| n.parse().ok()).unwrap_or(10_000);
        // SplitMix64: the same vault every run.
        let mut state = 7u64;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.hush");
        let mut v = Vault::create(&path, PASS).unwrap();
        let mut text = 0usize;
        for chunk in 0..notes.div_ceil(500) {
            let bodies: Vec<(String, String)> = (0..500.min(notes - chunk * 500))
                .map(|i| {
                    // Few common words and many rare ones, as in real text.
                    let body: Vec<String> = (0..400).map(|_| { let r = next(); format!("w{}", if r % 3 == 0 { r % 50 } else { (r >> 8) % 60_000 }) }).collect();
                    (format!("Note {}", chunk * 500 + i), body.join(" "))
                })
                .collect();
            text += bodies.iter().map(|(_, b)| b.len()).sum::<usize>();
            let new: Vec<NewNote> = bodies.iter().map(|(title, body)| NewNote { folder: "Bench", title, body, created_at: 1, updated_at: 1 }).collect();
            v.import_notes(&new).unwrap();
        }
        run_pragma(&v.conn, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        println!("{notes} notes, {} of text, vault file {}", super::super::byte_text(text as u64), super::super::byte_text(size(&path)));
        lose_an_index_page(&v);

        let mut at = Instant::now();
        let mut last = None;
        let result = v
            .check(&mut |p| {
                if last != Some(p.step) {
                    if let Some(step) = last {
                        println!("  {step:?}: {:.1?}", at.elapsed());
                    }
                    at = Instant::now();
                    last = Some(p.step);
                }
            }, &never)
            .unwrap();
        println!("  {:?}: {:.1?}", last.unwrap(), at.elapsed());
        println!("check of the damaged vault: {:?} in {} ms, {:?}", result.verdict, result.millis, result.search_index);

        let needed = v.rebuild_needed_bytes().unwrap();
        let rebuilt = v.rebuild_search_index(&plenty, &mut |_| {}, &never).unwrap().unwrap();
        println!(
            "rebuild: {} ms, free space asked {}, vault file after {}",
            rebuilt.millis,
            super::super::byte_text(needed),
            super::super::byte_text(size(&path))
        );
        let result = check(&v);
        println!("check after: {:?} in {} ms", result.verdict, result.millis);
        assert_eq!(result.verdict, CheckVerdict::Healthy);
    }

    /// Pages of an earlier state of the vault among pages of a later one, each page
    /// authentic: what the vault of #333 turned out to hold. The page check passes; the
    /// tables are damaged, and each finding is a line of its own.
    #[test]
    fn pages_of_an_earlier_state_are_found_as_vault_damage() {
        let (_dir, path, mut v) = filled(8);
        let rewrite = |v: &mut Vault, round: usize| {
            let ids: Vec<i64> =
                v.conn.prepare("SELECT id FROM notes ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
            for id in ids {
                let words: Vec<String> = (0..1500).map(|w| format!("w{}x{round}", w * 7 % 911)).collect();
                v.update_body(id, &words.join(" ")).unwrap();
            }
        };
        rewrite(&mut v, 0);
        run_pragma(&v.conn, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let earlier = std::fs::read(&path).unwrap();
        for round in 1..4 {
            rewrite(&mut v, round);
        }
        let page = v.page_size().unwrap() as usize;
        v.close().unwrap();
        let mut mixed = std::fs::read(&path).unwrap();
        for at in (page..earlier.len().min(mixed.len())).step_by(3 * page) {
            mixed[at..at + page].copy_from_slice(&earlier[at..at + page]);
        }
        std::fs::write(&path, mixed).unwrap();

        let v = Vault::open(&path, PASS).unwrap();
        let result = check(&v);
        assert_eq!(result.verdict, CheckVerdict::Damaged, "{result:?}");
        assert!(result.pages.is_empty(), "every page is authentic: {result:?}");
        let lines = result.structure.iter().chain(&result.search_index);
        assert!(lines.clone().all(|line| !line.contains('\n') && !line.starts_with("***")), "{result:?}");
    }

    #[test]
    fn integrity_lines_name_their_tree() {
        assert_eq!(tree_root("Tree 12 page 34 cell 5: Rowid 9 out of order"), Some(12));
        assert_eq!(tree_root("row 3 missing from index notes_list_folder"), None);
    }
}
