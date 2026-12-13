//! Importing `.epub` books as folders of chapter notes.
//! The fixtures are described in `tests/fixtures/import/epub/README.md`.

mod common;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use hush_lib::db::SearchQuery;
use hush_lib::import::{self, ImportReport};
use hush_lib::session::Session;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/epub");

fn unlocked() -> (tempfile::TempDir, Session) {
    let (dir, vault) = common::vault();
    let session = Session::default();
    session.unlock(vault, dir.path().join("vault.hush")).unwrap();
    (dir, session)
}

fn run(session: &Session, dry_run: bool) -> ImportReport {
    import::run(session, Path::new(FIXTURES), "Library", dry_run, &AtomicBool::new(false), |_| {}).unwrap()
}

#[test]
fn books_import_as_folders_of_chapters_in_reading_order() {
    let (_dir, session) = unlocked();
    let preview = run(&session, true);
    let report = run(&session, false);

    let folders: Vec<(&str, usize)> = report.folders.iter().map(|f| (f.folder.as_str(), f.count)).collect();
    assert_eq!(
        folders,
        [
            // The README of the fixtures.
            ("Library", 1),
            ("Library/harbour-epub2", 3),
            ("Library/harbour-epub3", 3),
            ("Library/lighthouse-handmade", 2),
        ]
    );
    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(skipped, [("protected.epub", "protected (DRM)")]);
    let warnings: Vec<(&str, &str)> = report.warnings.iter().map(|w| (w.path.as_str(), w.message.as_str())).collect();
    assert_eq!(
        warnings,
        [(
            "lighthouse-handmade/01 The Tower.epub",
            "a chapter could not be read and was left out: 'OEBPS/Text/missing.html' is missing"
        )]
    );
    assert!(report.unsupported.is_empty(), "{:?}", report.unsupported);
    // The preview says what the import does.
    assert_eq!(
        (preview.imported, preview.skipped_count, preview.files, preview.warning_count, preview.folder_count),
        (report.imported, report.skipped_count, report.files, report.warning_count, report.folder_count)
    );
    assert_eq!((report.imported, report.files), (9, 10));

    session
        .with_vault(|v| {
            for (book, version) in [("harbour-epub2", 2), ("harbour-epub3", 3)] {
                let folder = format!("Library/{book}");
                let mut notes = v.search(&SearchQuery { folder: Some(folder.clone()), ..Default::default() }).unwrap();
                notes.sort_by(|a, b| a.note.title.cmp(&b.note.title));
                let titles: Vec<&str> = notes.iter().map(|h| h.note.title.as_str()).collect();
                assert_eq!(titles, ["01 Tides", "02 The ferry", "03 The sea lock"], "EPUB {version}, in reading order");
                for hit in &notes {
                    let note = v.note(hit.note.id).unwrap();
                    assert_eq!(note.author.as_deref(), Some("Jan de Vries, Anna Bakker"), "{}", note.title);
                    assert!(note.body.contains("book: The Harbour Handbook"), "{}", note.body);
                }
                let tides = v.note(notes[0].note.id).unwrap();
                // The title page is in front of the first chapter, the colophon after the last.
                assert!(tides.body.contains("Written for the Hush test fixtures.\n\n# Tides"), "{}", tides.body);
                assert!(v.note(notes[2].note.id).unwrap().body.trim_end().ends_with("Set in the harbour office."));
                // Links between chapters are links between the notes; the image is gone.
                let link = format!("see [[{book}/02 The ferry|the ferry chapter]], and the [[{book}/03 The sea lock|lock]]");
                assert!(tides.body.contains(&link), "{}", tides.body);
                assert!(tides.body.contains("[https://example.org/tides](https://example.org/tides)"));
                assert!(!tides.body.contains("file0.png") && !tides.body.contains("!["), "{}", tides.body);
                let target = v.resolve_link_notes(&format!("{book}/02 The ferry")).unwrap();
                assert_eq!(target.notes.len(), 1, "the link finds the one chapter: {target:?}");
            }
            let tower = v.search(&SearchQuery { text: "cast iron".into(), ..Default::default() }).unwrap();
            assert_eq!(tower.iter().map(|h| h.note.title.as_str()).collect::<Vec<_>>(), ["01 The Tower"]);
            let body = v.note(tower[0].note.id).unwrap().body;
            assert!(
                body.contains(
                    "See the [[lighthouse-handmade/02 The Keepers of the Light|keepers]], note \
                     [[lighthouse-handmade/02 The Keepers of the Light|1]], this place, the picture and an appendix that is not in the book."
                ),
                "{body}"
            );
            Ok(())
        })
        .unwrap();

    // Importing again adds nothing: every chapter is already there.
    let again = run(&session, false);
    assert_eq!((again.imported, again.already_exist), (0, 9));
}

/// Real books, which are not in the repository: every `.epub` in the folder
/// `HUSH_BOOK_SAMPLES` is read, and cut and damaged copies of it are survived.
/// `HUSH_BOOK_SAMPLES=/books cargo test --test import_books -- --ignored --nocapture`
#[test]
#[ignore = "needs a folder of real books"]
fn real_books_are_read_and_damaged_copies_survived() {
    let folder = std::env::var("HUSH_BOOK_SAMPLES").expect("HUSH_BOOK_SAMPLES");
    let scratch = tempfile::tempdir().unwrap();
    let mut names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    for name in names.iter().filter(|n| n.to_string_lossy().ends_with(".epub")) {
        let started = std::time::Instant::now();
        let file = import::prepare_entries(Path::new(&folder), Path::new(name), &[]);
        let took = started.elapsed();
        let notes: Vec<_> = file.entries.iter().filter_map(|e| e.result.as_ref().ok()).collect();
        let text: usize = notes.iter().map(|p| p.body.len()).sum();
        let links: usize = notes.iter().map(|p| p.body.matches("[[").count()).sum();
        println!("{}: {} notes, {} kB of text, {links} links, {took:.0?}", name.to_string_lossy(), notes.len(), text / 1000);
        for entry in &file.entries {
            match &entry.result {
                Ok(p) => println!("    {} ({} kB){}", p.title, p.body.len() / 1000, if p.warnings.is_empty() { String::new() } else { format!(" {:?}", p.warnings) }),
                Err(e) => println!("    {}: {e}", entry.rel.display()),
            }
        }
        let bytes = std::fs::read(Path::new(&folder).join(name)).unwrap();
        let damaged = Path::new("damaged.epub");
        let survive = |bytes: &[u8]| {
            std::fs::write(scratch.path().join(damaged), bytes).unwrap();
            let _ = import::prepare_entries(scratch.path(), damaged, &[]);
        };
        for i in 1..40 {
            survive(&bytes[..bytes.len() * i / 40]);
        }
        for i in 0..80 {
            let mut bad = bytes.clone();
            let at = (bytes.len() - 1) * i / 80;
            bad[at] ^= 0x5A;
            survive(&bad);
        }
    }
}
