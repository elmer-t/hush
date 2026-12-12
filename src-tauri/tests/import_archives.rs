//! Importing `.zip` and `.gz` archives as folders of notes.
//! The fixtures are described in `tests/fixtures/import/archive/README.md`.

mod common;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use hush_lib::db::SearchQuery;
use hush_lib::import::{self, ImportReport};
use hush_lib::session::Session;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/archive");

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
fn archives_import_as_folders_and_the_preview_counts_the_same() {
    let (_dir, session) = unlocked();
    let preview = run(&session, true);
    let report = run(&session, false);

    let folders: Vec<(&str, usize)> = report.folders.iter().map(|f| (f.folder.as_str(), f.count)).collect();
    assert_eq!(
        folders,
        [
            // README.md and the note out of notes.txt.gz, in the place of the archive.
            ("", 2),
            ("harbour", 2),
            ("harbour/letters", 2),
            ("harbour/letters/deep", 1),
            ("nested", 1),
            ("nested/inner", 1),
        ]
    );
    assert_eq!(report.imported, 9);
    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(
        skipped,
        [
            ("bomb.zip", "unpacks to 412 times its size; up to 200 times is read"),
            ("locked.zip", "password-protected"),
            ("pictures.zip", "nothing to import among its 2 files"),
            ("traversal.zip", "an entry with an unsafe path ('../../outside.txt')"),
        ]
    );
    // Inside harbour.zip: a picture, the two files of the saved page, an .ini file.
    let unsupported: Vec<(&str, usize)> = report.unsupported.iter().map(|u| (u.format.as_str(), u.count)).collect();
    assert_eq!(unsupported, [("web page assets", 2), (".png", 1)]);
    assert_eq!(report.ignored, 1);
    // 8 files on disk; harbour.zip counts as its 9 files, nested.zip as its 2.
    assert_eq!(report.files, 8 - 2 + 9 + 2);

    // The preview says what the import does.
    assert_eq!(
        (preview.imported, preview.skipped_count, preview.files, preview.ignored, preview.folder_count),
        (report.imported, report.skipped_count, report.files, report.ignored, report.folder_count)
    );
    assert_eq!(preview.unsupported, report.unsupported);
    assert_eq!(
        preview.folders.iter().map(|f| (&f.folder, f.count)).collect::<Vec<_>>(),
        report.folders.iter().map(|f| (&f.folder, f.count)).collect::<Vec<_>>()
    );

    session
        .with_vault(|v| {
            let titles = |query: SearchQuery| -> Vec<String> {
                let mut titles: Vec<String> = v.search(&query).unwrap().into_iter().map(|h| h.note.title).collect();
                titles.sort();
                titles
            };
            let folder = |f: &str| SearchQuery { folder: Some(f.into()), ..Default::default() };
            assert_eq!(titles(folder("harbour/letters")), ["ferry", "jan", "piet"], "the subfolder is searched too");
            assert_eq!(titles(folder("nested")), ["inner note", "outer note"]);
            // A document in an archive goes through its reader, a page through the HTML converter.
            assert_eq!(titles(SearchQuery { text: "Vlieland".into(), ..Default::default() }), ["ferry"]);
            // (The README of the fixtures is a note here too, and has some of the same words.)
            assert!(titles(SearchQuery { text: "Saved page".into(), ..Default::default() }).contains(&"page".to_string()));
            assert!(titles(SearchQuery { text: "gzip".into(), ..Default::default() }).contains(&"notes".to_string()));
            assert!(titles(SearchQuery { text: "harmless".into(), ..Default::default() }).is_empty(), "nothing of traversal.zip");
            Ok(())
        })
        .unwrap();

    // Importing again adds nothing: every note is already there.
    let again = run(&session, false);
    assert_eq!((again.imported, again.already_exist), (0, 9));
}
