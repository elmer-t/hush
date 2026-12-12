//! Importing documents in formats without a reader, by the text that stands in them
//! uncompressed. The fixtures are described in `tests/fixtures/import/salvage/README.md`.

mod common;

use std::path::Path;
use std::sync::atomic::AtomicBool;

use hush_lib::db::SearchQuery;
use hush_lib::import::{self, ImportReport};
use hush_lib::session::Session;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/salvage");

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
fn old_documents_are_imported_by_their_text_and_marked() {
    let (_dir, session) = unlocked();
    let preview = run(&session, true);
    let report = run(&session, false);
    assert_eq!((preview.imported, preview.skipped_count, preview.warning_count), (report.imported, report.skipped_count, report.warning_count));

    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(
        skipped,
        [(
            "book.lit",
            "Microsoft Reader book (.lit), which Hush cannot read: convert it to EPUB outside Hush and import that"
        )]
    );
    // A picture, a program and a zip behind `.wps` give no note: they are counted.
    let unsupported: Vec<(&str, usize)> = report.unsupported.iter().map(|u| (u.format.as_str(), u.count)).collect();
    assert_eq!(unsupported, [("unrecognised .wps document", 2), ("zipped document", 1)]);
    // The README, the Word 97 file (read by the Word reader) and six salvaged files.
    assert_eq!(report.imported, 8);
    let salvaged: Vec<&str> =
        report.warnings.iter().filter(|w| w.message.starts_with("text salvaged from a ")).map(|w| w.path.as_str()).collect();
    assert_eq!(
        salvaged,
        ["harbour-office.wps", "harbour-office.wri", "poi-word2.doc", "tika-wordperfect50.wpd", "tika-wordperfect51.wpd", "tika-wordperfect6.wpd"]
    );
    let warning = &report.warnings.iter().find(|w| w.path == "harbour-office.wri").unwrap().message;
    assert_eq!(
        warning,
        "text salvaged from a Windows Write or Word for DOS document without a reader for the format: formatting is lost and stray characters are likely"
    );

    session
        .with_vault(|v| {
            let body = |title: &str| {
                let hits = v.search(&SearchQuery { folder: Some(String::new()), ..Default::default() }).unwrap();
                let hit = hits.into_iter().find(|h| h.note.title == title).unwrap_or_else(|| panic!("no note {title}"));
                v.note(hit.note.id).unwrap().body
            };
            // The same text three ways: Write (8-bit), a Works-like file (UTF-16), and Word's own reader.
            for title in ["harbour-office", "harbour-office (wri)"] {
                let body = body(title);
                assert!(body.starts_with("---\n") && body.contains("\nimport: salvaged\n"), "{title}: {body}");
                for expected in [
                    "The harbour office\n\nThe harbour office opens at seven in the morning and closes when the last ferry has left.",
                    "Café Zeezicht on the quay serves coffee to crews who wait for the tide; the owner, Zoë, knows every skipper by name.",
                    "Rules for the quay\n\nLines are made fast to the bollards and never to the railing.",
                    "Keep this letter with the ship",
                ] {
                    assert!(body.contains(expected), "{title}: {expected:?} missing from:\n{body}");
                }
                assert!(!body.contains("Arial") && !body.contains("Times New Roman"), "font names are no text: {body}");
            }
            assert!(!body("harbour-office-word97").contains("import: salvaged"), "a file with a reader is not salvaged");

            // WordPerfect 5.0 and 5.1: the words around the control codes are whole.
            let wp50 = body("tika-wordperfect50");
            assert!(wp50.contains("President’s phone call to Lucid\n\n96PC-1113 and -1114\n\nWith her historic six-month stay aboard the Russian Space Station Mir completed, U.S. astronaut Shannon W. Lucid accepts"), "{wp50}");
            assert!(wp50.contains("a U.S. record for long-duration human spaceflight"), "a soft return and a hyphen: {wp50}");
            let wp51 = body("tika-wordperfect51");
            assert!(wp51.contains("REPORT TITLE: Western Gulf of Alaska Petroleum Development Scenarios Transportation Systems Analysis."), "{wp51}");
            assert!(wp51.contains("PROJECT MANAGER(S): P. Eakland.\n\nAFFILIATION: Peter Eakland and Associates."), "{wp51}");
            // WordPerfect 6: spaces and returns are codes of their own.
            let wp6 = body("tika-wordperfect6");
            assert!(wp6.contains("APPENDIX 'A'\n\nAND FURTHER\n\nOn or about the test A.D. resist Cst. Test test, TEST KC t test test1-2."), "{wp6}");
            // Word 2: the text area the header names.
            let word2 = body("poi-word2");
            assert!(word2.contains("Mr. Benni Alexander Nokia Japan Co, Ltd 3GPPMEMBER (ARIB) FI +358 7180 68683"), "{word2}");
            assert!(word2.contains("Mr. Frédéric Bonneau NORTEL NETWORKS (EUROPE)"), "{word2}");

            // Searchable.
            let found = v.search(&SearchQuery { text: "bollards".into(), ..Default::default() }).unwrap();
            let mut titles: Vec<&str> = found.iter().map(|h| h.note.title.as_str()).collect();
            titles.sort();
            assert_eq!(titles, ["harbour-office", "harbour-office (wri)", "harbour-office-word97"]);
            Ok(())
        })
        .unwrap();
}
