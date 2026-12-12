//! Importing document formats that are not text: Word, OpenDocument, ….
//! The fixtures are described in `tests/fixtures/import/*/README.md`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use hush_lib::import::{self, CreatedFrom, ImportReport, PrepareError, Prepared};
use hush_lib::session::Session;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import");

fn fixture(name: &str) -> PathBuf {
    Path::new(FIXTURES).join(name)
}

fn prepare(name: &str) -> Result<Prepared, PrepareError> {
    import::prepare(Path::new(FIXTURES), Path::new(name), &[])
}

fn unlocked() -> (tempfile::TempDir, Session) {
    let (dir, vault) = common::vault();
    let session = Session::default();
    session.unlock(vault, dir.path().join("vault.hush")).unwrap();
    (dir, session)
}

fn run(session: &Session, source: &Path, dry_run: bool) -> ImportReport {
    import::run(session, source, "", dry_run, &AtomicBool::new(false), |_| {}).unwrap()
}

/// A folder holding `bytes` as `name`.
fn folder_with(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    dir
}

/// What every "Ferry notes" fixture must keep, whatever wrote it.
fn assert_ferry_notes(body: &str, with_link: bool) {
    for expected in [
        "Ferry notes",
        "The ferry to **Vlieland** was *late* again.",
        "Café prices rose to €4,50 — naïve of us to expect otherwise.",
        "## What we took",
        "- Bread\n- Cheese\n",
        "- A map\n\n1. Board at nine\n2. Arrive at eleven\n",
        "### Timetable",
        "| Day | Departure |\n| --- | --- |\n| Monday | 09:00 |\n| Tuesday | 10:30 |\n",
        "Zażółć gęślą jaźń. Ελληνικά. 日本語.",
    ] {
        assert!(body.contains(expected), "{expected:?} missing from:\n{body}");
    }
    if with_link {
        assert!(body.contains("See the [ferry site](https://example.com/ferry) for more."), "{body}");
        assert!(body.contains("    - Old Gouda\n"), "{body}");
        assert!(body.contains("again.[^"), "footnote mark:\n{body}");
        assert!(body.contains("]: Forty minutes, said the skipper."), "footnote text:\n{body}");
    }
}

#[test]
fn word_and_opendocument_files_keep_their_structure() {
    for (name, with_link) in [
        ("office/ferry-libreoffice.docx", true),
        ("office/ferry-pandoc.docx", true),
        ("office/ferry-libreoffice.odt", true),
        ("office/ferry-word-template.docx", false),
    ] {
        let p = prepare(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_ferry_notes(&p.body, with_link);
        assert!(p.title.starts_with("ferry-"), "title from the file name: {}", p.title);
        assert_eq!(p.folder, "office");
        assert!(p.warnings.is_empty(), "{name}: {:?}", p.warnings);
        insta::assert_snapshot!(name.replace(['/', '.'], "_"), p.body);
    }
}

#[test]
fn the_created_date_comes_from_the_document() {
    let p = prepare("office/ferry-word-template.docx").unwrap();
    assert_eq!(p.created_from, CreatedFrom::Document);
    assert_eq!(chrono::DateTime::from_timestamp_millis(p.created_at).unwrap().to_rfc3339(), "2004-03-12T10:15:00+00:00");
    // A document without one keeps the file date.
    assert_eq!(prepare("office/empty-date.docx").unwrap().created_from, CreatedFrom::Modified);
    assert_eq!(prepare("office/ferry-libreoffice.odt").unwrap().created_from, CreatedFrom::Document);
}

#[test]
fn protected_and_damaged_documents_are_skipped_with_a_reason() {
    assert_eq!(prepare("office/locked.docx").unwrap_err().to_string(), "password-protected");
    assert_eq!(prepare("office/locked.odt").unwrap_err().to_string(), "password-protected");

    let docx = fs::read(fixture("office/ferry-libreoffice.docx")).unwrap();
    let odt = fs::read(fixture("office/ferry-libreoffice.odt")).unwrap();
    let garbage: Vec<u8> = (0..4000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let source = folder_with(&[
        ("half.docx", &docx[..docx.len() / 2]),
        ("half.odt", &odt[..odt.len() / 2]),
        ("zip header then garbage.docx", &[b"PK\x03\x04".as_slice(), &garbage].concat()),
        ("garbage.docx", &garbage),
        ("good.docx", &docx),
    ]);
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), true);
    assert_eq!(report.imported, 1);
    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    for (path, message) in &skipped {
        assert!(message.starts_with("damaged or not a zip file"), "{path}: {message}");
    }
    // Not a zip at all: counted by what it is, as before.
    assert_eq!(report.unsupported, vec![import::FormatCount { format: "unrecognised .docx document".into(), count: 1 }]);
}

#[test]
fn every_truncation_of_a_document_is_survived() {
    // The release build aborts on a panic: a damaged file must give an error instead.
    for name in ["office/ferry-libreoffice.docx", "office/ferry-libreoffice.odt"] {
        let bytes = fs::read(fixture(name)).unwrap();
        let ext = name.rsplit('.').next().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = format!("cut.{ext}");
        for end in (0..bytes.len()).step_by(97) {
            fs::write(dir.path().join(&file), &bytes[..end]).unwrap();
            let _ = import::prepare(dir.path(), Path::new(&file), &[]);
        }
        // And with bytes flipped inside.
        for at in (0..bytes.len()).step_by(211) {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            fs::write(dir.path().join(&file), &bad).unwrap();
            let _ = import::prepare(dir.path(), Path::new(&file), &[]);
        }
    }
}

#[test]
fn a_word_file_is_recognised_behind_another_extension() {
    let docx = fs::read(fixture("office/ferry-libreoffice.docx")).unwrap();
    let odt = fs::read(fixture("office/ferry-libreoffice.odt")).unwrap();
    let source = folder_with(&[("old/named.doc", &docx), ("old/template.dotx", &docx), ("old/no extension", &odt), ("old/text.ott", &odt)]);
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), false);
    assert_eq!((report.imported, report.skipped_count), (4, 0));
    assert!(report.unsupported.is_empty(), "{:?}", report.unsupported);
    session
        .with_vault(|v| {
            let hits = v.search(&hush_lib::db::SearchQuery { text: "skipper".into(), ..Default::default() })?;
            let mut titles: Vec<String> = hits.into_iter().map(|h| h.note.title).collect();
            titles.sort();
            assert_eq!(titles, ["named", "no extension", "template", "text"]);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_document_without_text_is_skipped() {
    let (_dir, session) = unlocked();
    let source = folder_with(&[("pictures only.docx", &fs::read(fixture("office/empty.docx")).unwrap())]);
    let report = run(&session, source.path(), true);
    assert_eq!(report.imported, 0);
    assert_eq!(report.skipped[0].message, "no text in the document");
}

#[test]
fn word_binary_files_keep_their_text() {
    let p = prepare("word/ferry-libreoffice.doc").unwrap();
    for expected in [
        "# Ferry notes",
        "The ferry to **Vlieland** was *late* again.",
        "Café prices rose to €4,50 — naïve of us to expect otherwise.",
        "## What we took",
        "- Bread\n- Cheese\n    - Old Gouda\n- A map\n",
        "- Board at nine\n- Arrive at eleven\n",
        "| Day | Departure |\n| --- | --- |\n| Monday | 09:00 |\n| Tuesday | 10:30 |\n",
        "See the [ferry site](https://example.com/ferry) for more.",
        "Zażółć gęślą jaźń. Ελληνικά. 日本語.",
        "Forty minutes, said the skipper.",
    ] {
        assert!(p.body.contains(expected), "{expected:?} missing from:\n{}", p.body);
    }
    assert_eq!((p.title.as_str(), p.folder.as_str()), ("ferry-libreoffice", "word"));
    insta::assert_snapshot!("word_ferry-libreoffice_doc", p.body);

    // Saved by Word itself, from Word 6 to 2003.
    for (name, expected) in [
        ("word/poi-simple.doc", vec!["This is a simple file created with Word 97-SR2."]),
        ("word/poi-SampleDoc.doc", vec!["I am a test document", "This is page 1", "This is page two"]),
        (
            "word/poi-HeaderFooterUnicode.doc",
            vec!["GBP - £", "EUR - €", "Molière", "L'Avare ou l'École du mensonge", "*Les Précieuses ridicules.*"],
        ),
        ("word/poi-Word95.doc", vec!["The quick brown fox jumps over the lazy dog", "Last (4th) paragraph."]),
        ("word/poi-Word6.doc", vec!["The quick brown fox jumps over the lazy dog"]),
    ] {
        let p = prepare(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        for text in expected {
            assert!(p.body.contains(text), "{name}: {text:?} missing from:\n{}", p.body);
        }
        insta::assert_snapshot!(name.replace(['/', '.'], "_"), p.body);
    }
    // Headers and footers are dropped, as for .docx.
    let p = prepare("word/poi-HeaderFooterUnicode.doc").unwrap();
    assert!(!p.body.contains("simple header") && !p.body.contains("The footer"), "{}", p.body);
    assert_eq!(p.created_from, CreatedFrom::Document);
    assert_eq!(chrono::DateTime::from_timestamp_millis(p.created_at).unwrap().to_rfc3339(), "2008-08-09T17:33:00+00:00");
}

#[test]
fn word_files_that_cannot_be_read_say_why() {
    assert_eq!(prepare("word/poi-PasswordProtected.doc").unwrap_err().to_string(), "password-protected");

    let doc = fs::read(fixture("word/poi-SampleDoc.doc")).unwrap();
    let locked_docx = fs::read(fixture("office/locked.docx")).unwrap();
    let ole = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
    let utf16 = |name: &str| name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let (embedded_name, encrypted_name) = (utf16("WordDocument"), utf16("EncryptedPackage"));
    let source = folder_with(&[
        ("half.doc", &doc[..doc.len() / 2]),
        // An encrypted .docx is an OLE file whatever its extension says.
        ("locked.doc", &locked_docx),
        ("word 2.doc", &[b"\xDB\xA5\x2D\x00".as_slice(), &[0u8; 600]].concat()),
        ("word for dos.doc", &[b"\x31\xBE\x00\x00".as_slice(), &[0u8; 600]].concat()),
        ("sheet.doc", &[ole.as_slice(), &[0u8; 2000]].concat()),
        ("works.wps", &[ole.as_slice(), &[0u8; 2000]].concat()),
        // Another program's file that embeds a Word file carries its stream name.
        ("embeds word.wps", &[ole.as_slice(), &[0u8; 2000], embedded_name.as_slice()].concat()),
        ("locked sheet.bak", &[ole.as_slice(), &[0u8; 2000], encrypted_name.as_slice()].concat()),
        ("good.dot", &doc),
        ("renamed.bak", &doc),
    ]);
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), true);
    assert_eq!(report.imported, 2, "a Word file is read behind any extension");
    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert_eq!(skipped[0].0, "half.doc");
    assert!(skipped[0].1.starts_with("damaged or not a readable Word file"), "{}", skipped[0].1);
    assert_eq!(skipped[1], ("locked.doc", "password-protected"));
    assert_eq!(skipped[2], ("sheet.doc", "damaged or not a readable Word file (no text stream)"));
    // Older than Word 6, or not Word at all: named, for the text-salvage issue.
    let unsupported: Vec<(&str, usize)> = report.unsupported.iter().map(|u| (u.format.as_str(), u.count)).collect();
    assert_eq!(
        unsupported,
        [("Works document", 2), ("Office document", 1), ("Windows Write or Word for DOS document", 1), ("Word 2 document", 1)]
    );
}

#[test]
fn every_truncation_of_a_word_file_is_survived() {
    for name in ["word/ferry-libreoffice.doc", "word/poi-SampleDoc.doc", "word/poi-Word95.doc", "word/poi-Word6.doc"] {
        let bytes = fs::read(fixture(name)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        for end in (0..bytes.len()).step_by(bytes.len() / 120 + 1) {
            fs::write(dir.path().join("cut.doc"), &bytes[..end]).unwrap();
            no_panic(import::prepare(dir.path(), Path::new("cut.doc"), &[]));
        }
        for at in (0..bytes.len()).step_by(bytes.len() / 250 + 1) {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            fs::write(dir.path().join("cut.doc"), &bad).unwrap();
            no_panic(import::prepare(dir.path(), Path::new("cut.doc"), &[]));
        }
    }
}

/// The Word reader turns a panic on its own thread into an error. The release build
/// aborts instead, so such an error fails the test like a panic here would.
fn no_panic<T>(result: Result<T, import::PrepareError>) {
    if let Err(e) = result {
        let reason = e.to_string();
        assert!(!reason.contains("reader panicked"), "{reason}");
    }
}
