//! Importing Kindle and Palm e-books (`.mobi`, `.azw3`, `.prc`, `.pdb`).
//! The fixtures are described in `tests/fixtures/import/kindle/README.md`.

mod common;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use hush_lib::db::SearchQuery;
use hush_lib::import::{self, ImportReport};
use hush_lib::session::Session;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/kindle");

fn unlocked() -> (tempfile::TempDir, Session) {
    let (dir, vault) = common::vault();
    let session = Session::default();
    session.unlock(vault, dir.path().join("vault.hush")).unwrap();
    (dir, session)
}

fn run(session: &Session, dry_run: bool) -> ImportReport {
    import::run(session, Path::new(FIXTURES), "", dry_run, &AtomicBool::new(false), |_| {}).unwrap()
}

#[test]
fn kindle_and_palm_books_import_with_their_text_title_and_author() {
    let (_dir, session) = unlocked();
    let preview = run(&session, true);
    let report = run(&session, false);

    let folders: Vec<(&str, usize)> = report.folders.iter().map(|f| (f.folder.as_str(), f.count)).collect();
    assert_eq!(
        folders,
        [
            // The README and the PalmDoc text, which is one note.
            ("", 2),
            // harbour.mobi, harbour.azw3 and harbour.prc: three books of three chapters in one folder.
            ("harbour", 9),
            ("harbour-both", 3),
        ]
    );
    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(skipped, [("protected.mobi", "protected (DRM)")]);
    // By what the header says, not by the extension: debug symbols and a format that is not read.
    let unsupported: Vec<(&str, usize)> = report.unsupported.iter().map(|u| (u.format.as_str(), u.count)).collect();
    assert_eq!(unsupported, [(".pdb", 1), ("eReader book", 1)]);
    assert_eq!(
        (preview.imported, preview.skipped_count, preview.files, preview.warning_count, preview.folder_count),
        (report.imported, report.skipped_count, report.files, report.warning_count, report.folder_count)
    );
    assert_eq!(report.imported, 14);

    session
        .with_vault(|v| {
            let in_folder = |folder: &str| {
                let mut notes = v.search(&SearchQuery { folder: Some(folder.into()), ..Default::default() }).unwrap();
                notes.sort_by(|a, b| a.note.title.cmp(&b.note.title));
                notes.into_iter().map(|h| v.note(h.note.id).unwrap()).collect::<Vec<_>>()
            };
            let both = in_folder("harbour-both");
            let titles: Vec<&str> = both.iter().map(|n| n.title.as_str()).collect();
            assert_eq!(titles, ["01 Tides", "02 The ferry", "03 The sea lock"], "named by the book's contents page");
            for note in &both {
                assert_eq!(note.author.as_deref(), Some("Jan de Vries, Anna Bakker"), "{}", note.title);
                assert!(note.body.contains("book: The Harbour Handbook"), "{}", note.body);
            }
            // Complete: the first words of the title page, every chapter's last sentence, the colophon.
            assert!(both[0].body.contains("Written for the Hush test fixtures."));
            assert!(both[0].body.contains("writes the corrections in pencil in the margin.\n\nFor the crossing times"));
            assert!(both[1].body.contains("Return tickets are valid for a month."));
            assert!(both[2].body.contains("with the name of the ship and the time.") && both[2].body.contains("Set in the harbour office."));
            // Links by position in the file are links to the chapter that holds it.
            assert!(both[0].body.contains("see [[harbour-both/02 The ferry|the ferry chapter]]"), "{}", both[0].body);
            assert!(both[1].body.contains("depend on the [[harbour-both/01 Tides|tides]]."), "{}", both[1].body);
            assert!(!both[0].body.contains("!["), "the image is gone: {}", both[0].body);

            // The same book three times in `harbour`: `.mobi`, `.prc` (the same bytes) and `.azw3`.
            let harbour = in_folder("harbour");
            let titles: Vec<&str> = harbour.iter().map(|n| n.title.as_str()).collect();
            assert_eq!(
                titles,
                [
                    "01 Tides",
                    "01 Tides (mobi)",
                    "01 Tides (prc)",
                    "02 The ferry",
                    "02 The ferry (mobi)",
                    "02 The ferry (prc)",
                    "03 The sea lock",
                    "03 The sea lock (mobi)",
                    "03 The sea lock (prc)",
                ]
            );
            // KF8 (`.azw3`): headings kept, text complete and in order, author set.
            let kf8 = &harbour[0];
            assert_eq!(kf8.author.as_deref(), Some("Jan de Vries, Anna Bakker"));
            let (title_page, chapter, last) = (
                kf8.body.find("Written for the Hush test fixtures.").unwrap(),
                kf8.body.find("# Tides").unwrap(),
                kf8.body.find("The pier at low water").unwrap(),
            );
            assert!(title_page < chapter && chapter < last, "{}", kf8.body);
            assert!(kf8.body.contains("see the ferry chapter, and the lock for passage"), "links in KF8 are their words: {}", kf8.body);
            assert!(!kf8.body.contains("kindle:") && !kf8.body.contains("calibre"), "{}", kf8.body);

            let palmdoc = v.search(&SearchQuery { text: "pencil".into(), folder: Some(String::new()), ..Default::default() }).unwrap();
            let palmdoc: Vec<_> = palmdoc.into_iter().filter(|h| h.note.folder.is_empty()).collect();
            assert_eq!(palmdoc.iter().map(|h| h.note.title.as_str()).collect::<Vec<_>>(), ["harbour-palmdoc"]);
            let body = v.note(palmdoc[0].note.id).unwrap().body;
            assert!(body.contains("book: The Harbour Handbook") && body.trim_end().ends_with("Set in the harbour office."), "{body}");
            Ok(())
        })
        .unwrap();

    let again = run(&session, false);
    assert_eq!((again.imported, again.already_exist), (0, 14));
}

/// Real books, which are not in the repository: every Kindle or Palm book in the
/// folder `HUSH_KINDLE_SAMPLES` is read, and cut and damaged copies of it are survived.
/// `HUSH_KINDLE_SAMPLES=/books cargo test --release --test import_kindle -- --ignored --nocapture`
#[test]
#[ignore = "needs a folder of real books"]
fn real_books_are_read_and_damaged_copies_survived() {
    let folder = std::env::var("HUSH_KINDLE_SAMPLES").expect("HUSH_KINDLE_SAMPLES");
    let scratch = tempfile::tempdir().unwrap();
    let mut names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    for name in names {
        let extension = Path::new(&name).extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if !["mobi", "azw", "azw3", "prc", "pdb"].contains(&extension.as_str()) {
            continue;
        }
        let started = std::time::Instant::now();
        let file = import::prepare_entries(Path::new(&folder), Path::new(&name), &[]);
        let took = started.elapsed();
        let notes: Vec<_> = file.entries.iter().filter_map(|e| e.result.as_ref().ok()).collect();
        let text: usize = notes.iter().map(|p| p.body.len()).sum();
        let links: usize = notes.iter().map(|p| p.body.matches("[[").count()).sum();
        println!("{}: {} notes, {} kB of text, {links} links, {took:.0?}", name.to_string_lossy(), notes.len(), text / 1000);
        for entry in file.entries.iter().take(12) {
            match &entry.result {
                Ok(p) => println!("    {} ({} kB) {:?}", p.title, p.body.len() / 1000, p.warnings),
                Err(e) => println!("    {}: {e}", entry.rel.display()),
            }
        }
        let bytes = std::fs::read(Path::new(&folder).join(&name)).unwrap();
        let damaged = format!("damaged.{extension}");
        let survive = |bytes: &[u8]| {
            std::fs::write(scratch.path().join(&damaged), bytes).unwrap();
            let _ = import::prepare_entries(scratch.path(), Path::new(&damaged), &[]);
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
        // The headers: the record list, the PalmDoc and the MOBI header.
        let first = u32::from_be_bytes(bytes[78..82].try_into().unwrap()) as usize;
        for at in (0..300).chain(first..(first + 300).min(bytes.len())).step_by(3) {
            let mut bad = bytes.clone();
            bad[at] = bad[at].wrapping_add(0x81);
            survive(&bad);
        }
    }
}
