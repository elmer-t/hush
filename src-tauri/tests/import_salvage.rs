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
            assert!(wp6.trim_end().ends_with("APPENDIX 'A'\n\nAND FURTHER\n\nOn or about the test A.D. resist Cst. Test test, TEST KC t test test1-2."), "{wp6}");
            // Word 2: the text area the header names.
            let word2 = body("poi-word2");
            assert!(word2.contains("Mr. Benni Alexander Nokia Japan Co, Ltd 3GPPMEMBER (ARIB) FI +358 7180 68683"), "{word2}");
            assert!(word2.contains("Mr. Frédéric Bonneau NORTEL NETWORKS (EUROPE)"), "{word2}");
            assert!(!word2.contains("PARTICIPANTS LIST") && !word2.contains("Page:"), "the page header and footer are not text: {word2}");

            // Searchable.
            let found = v.search(&SearchQuery { text: "bollards".into(), ..Default::default() }).unwrap();
            let mut titles: Vec<&str> = found.iter().map(|h| h.note.title.as_str()).collect();
            titles.sort();
            assert_eq!(titles, ["harbour-office", "harbour-office (wri)", "harbour-office-word97"]);
            for (word, title) in [("spaceflight", "tika-wordperfect50"), ("Kodiak", "tika-wordperfect51"), ("APPENDIX", "tika-wordperfect6"), ("Korinek", "poi-word2")] {
                let found = v.search(&SearchQuery { text: word.into(), ..Default::default() }).unwrap();
                assert_eq!(found.iter().map(|h| h.note.title.as_str()).collect::<Vec<_>>(), [title], "{word}");
            }
            Ok(())
        })
        .unwrap();
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(FIXTURES).join(name)).unwrap()
}

/// What `prepare_entries` makes of `name` in `folder`: the note bodies, or the reasons.
fn prepared(folder: &Path, name: &str) -> Vec<(String, Result<String, String>)> {
    let file = import::prepare_entries(folder, Path::new(name), &[]);
    file.entries.into_iter().map(|e| (e.rel.to_string_lossy().replace('\\', "/"), e.result.map(|p| p.body).map_err(|e| e.to_string()))).collect()
}

#[test]
fn files_that_are_no_documents_and_damaged_ones_give_no_note() {
    let scratch = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(scratch.path().join(name), bytes).unwrap();
    let outcome = |name: &str| prepared(scratch.path(), name).remove(0).1;
    let prose = "The harbour office opens at seven in the morning and closes when the last ferry has left. ".repeat(40);

    // Programs, media, archives and databases behind a document's name, full of sentences.
    for (name, head) in [
        ("elf.wps", &b"\x7FELF\x02\x01\x01\0\0\0\0\0\0\0\0\0"[..]),
        ("lyrics.wps", b"ID3\x03\0\0\0\0\x1F\x76USLT"),
        ("tape.doc", b"\0\0\0\0\0\0\0\0"),
        ("data.doc", b"SQLite format 3\0"),
        ("picture.wps", b"\xFF\xD8\xFF\xE0\0\x10JFIF"),
        ("program.wps", b"MZ\x90\0\x03\0\0\0"),
    ] {
        write(name, &[head, &[0u8; 64], prose.as_bytes(), &[0u8; 64]].concat());
        let reason = outcome(name).unwrap_err();
        assert!(reason.contains("not supported yet"), "{name} is counted, not read: {reason}");
    }

    // Cut off and damaged documents: a note of what is left, or a reason. Never a crash.
    for name in ["harbour-office.wri", "harbour-office.wps", "tika-wordperfect51.wpd", "tika-wordperfect6.wpd", "poi-word2.doc"] {
        let bytes = fixture(name);
        for i in 0..25 {
            write(name, &bytes[..bytes.len() * i / 25]);
            let _ = outcome(name);
            let mut bad = bytes.clone();
            let at = (bytes.len() - 1) * i / 25;
            bad[at..(at + 16).min(bytes.len())].fill(0xFF);
            write(name, &bad);
            let _ = outcome(name);
        }
        write(name, &bytes[..12]);
        let reason = outcome(name).unwrap_err();
        assert!(reason.contains("too little readable text") || reason.contains("not supported yet") || reason.contains("damaged"), "{name}: {reason}");
    }

    // More text than a note holds.
    let mut long = vec![0u8; 128];
    long[..2].copy_from_slice(&[0x31, 0xBE]);
    long[4..6].copy_from_slice(&[0x00, 0xAB]);
    long[96] = 3;
    let mut line = 0u32;
    while long.len() < 11 << 20 {
        line += 1;
        long.extend(format!("Entry {line}: the ferry left the quay on time and the harbour office wrote it in the register.\r\n").bytes());
    }
    let end = long.len() as u32;
    long[14..18].copy_from_slice(&end.to_le_bytes());
    write("long.wri", &long);
    assert!(outcome("long.wri").unwrap_err().starts_with("too large to import as text (1"), "{:?}", outcome("long.wri"));

    // A source file over the cap is not read, and the reason says so.
    for (name, head) in [("huge.wpd", &b"\xFFWPC\x10\0\0\0\x01\x0A\0\0"[..]), ("huge.wps", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"), ("huge.doc", b"\xDB\xA5\x2D\0")] {
        let file = std::fs::File::create(scratch.path().join(name)).unwrap();
        std::io::Write::write_all(&mut &file, head).unwrap();
        file.set_len(150 << 20).unwrap();
        assert_eq!(outcome(name).unwrap_err(), "source file too large to read (150 MB; documents up to 100 MB are read)", "{name}");
    }

    // A sheet with a Word name is no text document.
    let mut sheet = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
    sheet.extend([0; 504]);
    sheet.extend(prose.as_bytes());
    sheet.extend("Workbook".encode_utf16().flat_map(u16::to_le_bytes));
    write("sheet.doc", &sheet);
    assert_eq!(outcome("sheet.doc").unwrap_err(), "damaged or not a readable Word file (no text stream)");
}

#[test]
fn documents_in_an_archive_are_salvaged_the_same() {
    use std::io::Write;
    let scratch = tempfile::tempdir().unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(scratch.path().join("old.zip")).unwrap());
    for name in ["harbour-office.wri", "tika-wordperfect51.wpd", "book.lit", "program.wps"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&fixture(name)).unwrap();
    }
    zip.finish().unwrap();
    let entries = prepared(scratch.path(), "old.zip");
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["old/book.lit", "old/harbour-office.wri", "old/program.wps", "old/tika-wordperfect51.wpd"]);
    assert!(entries[0].1.as_ref().unwrap_err().starts_with("Microsoft Reader book (.lit)"));
    let letter = entries[1].1.as_ref().unwrap();
    assert!(letter.contains("import: salvaged") && letter.contains("Lines are made fast to the bollards"), "{letter}");
    assert!(entries[2].1.is_err());
    assert!(entries[3].1.as_ref().unwrap().contains("AFFILIATION: Peter Eakland and Associates."));
}

#[test]
fn an_import_rule_does_not_change_the_mark() {
    use hush_lib::import::rules::{Rule, Source, Target};
    let rule = Rule {
        name: "mark".into(),
        enabled: true,
        source: Source::FileName,
        lines: 0,
        pattern: "^(harbour)".into(),
        target: Target::Attribute("import".into()),
        map: Vec::new(),
        strip: false,
    };
    let rules = [rule.compile().unwrap()];
    let note = import::prepare(Path::new(FIXTURES), Path::new("harbour-office.wri"), &rules).unwrap();
    assert!(note.body.contains("\nimport: salvaged\n") && !note.body.contains("import: harbour"), "{}", note.body);
}
