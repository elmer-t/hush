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
    let no_text = |format: &str| format!("{format}: no reader for this format, and too little readable text in it to salvage");
    assert_eq!(skipped[1].0, "half.doc");
    assert!(skipped[1].1.starts_with("damaged or not a readable Word file"), "{}", skipped[1].1);
    let rest: Vec<(&str, String)> = skipped.iter().filter(|s| s.0 != "half.doc").map(|s| (s.0, s.1.to_string())).collect();
    assert_eq!(
        rest,
        [
            // Older than Word 6, or not Word at all: their text is looked for, and here there is none.
            ("embeds word.wps", no_text("Works document")),
            ("locked.doc", "password-protected".to_string()),
            ("sheet.doc", "damaged or not a readable Word file (no text stream)".to_string()),
            ("word 2.doc", no_text("Word 2 document")),
            ("word for dos.doc", no_text("Windows Write or Word for DOS document")),
            ("works.wps", no_text("Works document")),
        ]
    );
    // An OLE file behind a name that is no document's is counted, not searched.
    let unsupported: Vec<(&str, usize)> = report.unsupported.iter().map(|u| (u.format.as_str(), u.count)).collect();
    assert_eq!(unsupported, [("Office document", 1)]);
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

#[test]
fn pdf_files_become_paragraphs() {
    let p = prepare("pdf/report-libreoffice.pdf").unwrap();
    assert_eq!(p.title, "report-libreoffice", "the title is the file name, not the PDF's title field");
    for paragraph in [
        "Harbour report\n",
        "The ferry to Vlieland left forty minutes late on Monday because the tide was lower than the table said, and the skipper would not take the short channel with a full deck of cars. Café prices on board rose to €4,50, which nobody liked.\n",
        "Zażółć gęślą jaźń. The new timetable starts in April:",
        // The second page follows after a blank line, without a marker or a page number.
        "Second page\n\nThe second page holds the list of repairs.",
    ] {
        assert!(p.body.contains(paragraph), "{paragraph:?} missing from:\n{}", p.body);
    }
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.created_from, CreatedFrom::Document);
    assert_eq!(chrono::DateTime::from_timestamp_millis(p.created_at).unwrap().to_rfc3339(), "2026-12-12T11:20:23+00:00");
    insta::assert_snapshot!("pdf_report-libreoffice", p.body);

    // Two columns: the left one whole, then the right one, each paragraph on one line.
    let p = prepare("pdf/two-columns.pdf").unwrap();
    assert_eq!(p.title, "two-columns");
    let marks: Vec<usize> = (0..8)
        .map(|i| format!("(L{i})"))
        .chain(["Evening".to_string()])
        .chain((0..16).map(|i| format!("(R{i})")))
        .map(|mark| p.body.find(&mark).unwrap_or_else(|| panic!("{mark} missing from:\n{}", p.body)))
        .collect();
    assert!(marks.is_sorted(), "reading order: {marks:?}\n{}", p.body);
    assert!(
        p.body.contains("Freight goes on first. Cars wait on the east side of the quay until the deck hand waves them on, one row at a time, heaviest in the middle. (L1)\n"),
        "{}",
        p.body
    );
    insta::assert_snapshot!("pdf_two-columns", p.body);

    // Only an owner password (no copying, no printing): it opens like any PDF.
    let p = prepare("pdf/print-only.pdf").unwrap();
    assert!(p.body.contains("The second page holds the list of repairs."), "{}", p.body);
    assert_eq!(p.created_from, CreatedFrom::Document, "the date is encrypted too");
}

#[test]
fn pdf_files_that_cannot_be_read_say_why() {
    assert_eq!(prepare("pdf/scanned.pdf").unwrap_err().to_string(), "no text, scanned pages");
    assert_eq!(prepare("pdf/locked.pdf").unwrap_err().to_string(), "password-protected");
    assert_eq!(prepare("pdf/locked-rc4.pdf").unwrap_err().to_string(), "password-protected");

    let pdf = fs::read(fixture("pdf/report-libreoffice.pdf")).unwrap();
    let source = folder_with(&[
        ("half.pdf", &pdf[..pdf.len() / 2]),
        ("stub.pdf", b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n1 0 obj"),
        ("renamed.dat", &pdf),
        ("scan.pdf", &fs::read(fixture("pdf/scanned.pdf")).unwrap()),
    ]);
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), true);
    assert_eq!(report.imported, 1, "a PDF is read behind any extension");
    assert!(report.unsupported.is_empty(), "{:?}", report.unsupported);
    let skipped: Vec<(&str, &str)> = report.skipped.iter().map(|s| (s.path.as_str(), s.message.as_str())).collect();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert_eq!(skipped[0].0, "half.pdf");
    assert!(skipped[0].1.starts_with("damaged or not a readable PDF"), "{}", skipped[0].1);
    assert_eq!(skipped[1], ("scan.pdf", "no text, scanned pages"));
    assert!(skipped[2].1.starts_with("damaged or not a readable PDF"), "{}", skipped[2].1);
}

#[test]
fn every_truncation_of_a_pdf_is_survived() {
    // The release build aborts on a panic: a damaged file must give an error or text.
    // Fewer copies of the encrypted files: deriving their keys is slow in a debug build.
    for (name, cuts, flips) in [
        ("pdf/report-libreoffice.pdf", 150, 400),
        ("pdf/two-columns.pdf", 150, 400),
        ("pdf/scanned.pdf", 150, 400),
        ("pdf/locked.pdf", 30, 60),
        ("pdf/locked-rc4.pdf", 30, 60),
        ("pdf/print-only.pdf", 30, 60),
    ] {
        let bytes = fs::read(fixture(name)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        for end in (0..bytes.len()).step_by(bytes.len() / cuts + 1) {
            fs::write(dir.path().join("cut.pdf"), &bytes[..end]).unwrap();
            let _ = import::prepare(dir.path(), Path::new("cut.pdf"), &[]);
        }
        for at in (0..bytes.len()).step_by(bytes.len() / flips + 1) {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            fs::write(dir.path().join("cut.pdf"), &bad).unwrap();
            let _ = import::prepare(dir.path(), Path::new("cut.pdf"), &[]);
        }
    }
}

#[test]
fn mail_becomes_a_note_with_its_headers() {
    // A number for a name: the subject is the title.
    let p = prepare("mail/00012.eml").unwrap();
    assert_eq!(p.title, "Ferry times for the café crew");
    assert_eq!(p.created_from, CreatedFrom::Document);
    assert_eq!(chrono::DateTime::from_timestamp_millis(p.created_at).unwrap().to_rfc3339(), "2004-03-12T09:15:00+00:00");
    for expected in [
        "subject: Ferry times for the café crew\n",
        "author: Jan de Vries\n",
        "author_email: jan@example.org\n",
        // The HTML part, not the plain one.
        "The ferry leaves at **seven**; the café opens at six. Zażółć gęślą jaźń.",
        "- Monday 09:00\n- Tuesday 10:30\n",
        "[the ferry site](https://example.com/ferry)",
        "**Attachments (not imported):** timetable 2004.pdf, quay.png\n",
    ] {
        assert!(p.body.contains(expected), "{expected:?} missing from:\n{}", p.body);
    }
    assert!(!p.body.contains("plain version") && !p.body.contains("color:red"), "{}", p.body);
    insta::assert_snapshot!("mail_00012_eml", p.body);

    // A name that says something stays the title.
    assert_eq!(prepare("mail/Ferry times.eml").unwrap().title, "Ferry times");

    let p = prepare("mail/post.nws").unwrap();
    assert_eq!(p.title, "post");
    assert!(p.body.contains("> Vaart de boot in maart?\n\nJa, elke dag om zeven uur. Het café is open."), "{}", p.body);
    assert!(p.body.contains("author: skipper@example.org\n"), "{}", p.body);
    insta::assert_snapshot!("mail_post_nws", p.body);
}

#[test]
fn the_headers_of_a_message_go_before_the_rules() {
    use hush_lib::import::rules::Rule;
    // The default rules read "From:", "Date:" and "Subject:" lines at the top of a
    // text: in a reply those are the headers of the message that is quoted.
    let reply = "From: Jan de Vries <jan@example.org>\r\nSubject: Re: Dr Jansen 2003-11-02\r\nDate: Fri, 12 Mar 2004 10:15:00 +0100\r\n\r\n\
                 From: Piet <piet@example.org>\r\nDate: 1 Feb 2001\r\nSubject: Old news\r\n\r\nSee above.\r\n";
    let source = folder_with(&[("00077.eml", reply.as_bytes()), ("Feb 2004.eml", reply.as_bytes())]);
    let rules: Vec<_> = Rule::defaults().iter().map(|r| r.compile().unwrap()).collect();
    let p = import::prepare(source.path(), Path::new("00077.eml"), &rules).unwrap();
    assert_eq!(p.title, "Re: Dr Jansen 2003-11-02", "the subject, which no file-name rule has seen");
    assert_eq!(p.created_from, CreatedFrom::Document);
    assert_eq!(chrono::DateTime::from_timestamp_millis(p.created_at).unwrap().to_rfc3339(), "2004-03-12T09:15:00+00:00");
    assert!(p.body.contains("author: Jan de Vries\n") && p.body.contains("author_email: jan@example.org\n"), "{}", p.body);
    assert!(!p.body.contains("piet@example.org\n---") && !p.body.contains("author: Piet"), "{}", p.body);
    assert!(!p.body.contains("dream"), "no tag from a rule on the file name:\n{}", p.body);
    // A name with a month in it says something.
    assert_eq!(import::prepare(source.path(), Path::new("Feb 2004.eml"), &rules).unwrap().title, "Feb 2004");
}

#[test]
fn a_web_archive_is_its_page() {
    let p = prepare("mail/harbour.mht").unwrap();
    assert_eq!(p.title, "harbour");
    assert_eq!(chrono::DateTime::from_timestamp_millis(p.created_at).unwrap().to_rfc3339(), "2004-03-14T11:00:00+00:00");
    for expected in ["# Harbour office", "Opening hours of the café: six to nine. Prices from €4,50.", "| Monday | 09:00 |"] {
        assert!(p.body.contains(expected), "{expected:?} missing from:\n{}", p.body);
    }
    for unwanted in ["Attachments", "Internet Explorer", "author", "=E9", "Content-Type"] {
        assert!(!p.body.contains(unwanted), "{unwanted:?} in:\n{}", p.body);
    }
    insta::assert_snapshot!("mail_harbour_mht", p.body);
}

#[test]
fn ansi_text_keeps_its_columns() {
    let p = prepare("ansi/welcome.ans").unwrap();
    assert_eq!(p.title, "welcome");
    assert_eq!(p.created_from, CreatedFrom::Modified, "the file's own date: the record after Ctrl-Z is not read");
    let screen = "```\n╔══════════════════════╗\n║  FERRY BBS           ║\n║  café open 6─9        ║\n╚══════════════════════╝\n```\n";
    assert!(p.body.ends_with(screen), "{}", p.body);
    // The same behind a text extension, found by its first bytes.
    let p = prepare("ansi/menu.txt").unwrap();
    assert!(p.body.ends_with("```\n[1] Timetable\n[2] Café prices\n```\n"), "{}", p.body);
}

#[test]
fn mail_that_is_damaged_or_no_mail_is_survived() {
    let eml = fs::read(fixture("mail/00012.eml")).unwrap();
    let mht = fs::read(fixture("mail/harbour.mht")).unwrap();
    let ans = fs::read(fixture("ansi/welcome.ans")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [("cut.eml", &eml), ("cut.mht", &mht), ("cut.ans", &ans)] {
        for end in 0..bytes.len() {
            fs::write(dir.path().join(name), &bytes[..end]).unwrap();
            let _ = import::prepare(dir.path(), Path::new(name), &[]);
        }
        for at in (0..bytes.len()).step_by(3) {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            fs::write(dir.path().join(name), &bad).unwrap();
            let _ = import::prepare(dir.path(), Path::new(name), &[]);
        }
    }
    // Text behind a mail extension stays the text it is; mail headers in a file
    // without an extension stay plain text, as before.
    let source = folder_with(&[
        ("note.eml", b"Just a note.\r\nNothing more.\r\n"),
        ("saved message", &eml),
        ("only attachments.eml", b"From: jan@example.org\r\nSubject: Photos\r\nContent-Type: image/png; name=\"a.png\"\r\nContent-Disposition: attachment; filename=\"a.png\"\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n"),
        ("empty.eml", b"From: jan@example.org\r\nSubject: Nothing\r\n\r\n"),
    ]);
    let note = import::prepare(source.path(), Path::new("note.eml"), &[]).unwrap();
    assert!(note.body.contains("Just a note."), "{}", note.body);
    let saved = import::prepare(source.path(), Path::new("saved message"), &[]).unwrap();
    assert!(saved.body.contains("Subject: Ferry times"), "the headers are still text:\n{}", saved.body);
    let photos = import::prepare(source.path(), Path::new("only attachments.eml"), &[]).unwrap();
    assert!(photos.body.ends_with("**Attachments (not imported):** a.png\n"), "{}", photos.body);
    // Colour codes in UTF-8 text of today: not DOS text.
    fs::write(source.path().join("capture.txt"), "\u{1b}[1mcafé\u{1b}[0m open\n").unwrap();
    let capture = import::prepare(source.path(), Path::new("capture.txt"), &[]).unwrap();
    assert!(capture.body.contains("café") && !capture.body.contains("```"), "{}", capture.body);
    let empty = import::prepare(source.path(), Path::new("empty.eml"), &[]).unwrap_err();
    assert_eq!(empty.to_string(), "no text in the message");
}

/// For a folder of real files, which the repository does not hold:
/// `HUSH_DOCUMENT_SAMPLES=<folder> cargo test --release --test import_documents real_documents -- --ignored --nocapture`.
/// Prints what each file gives and how long it takes, then reads damaged copies of it.
#[test]
#[ignore = "needs HUSH_DOCUMENT_SAMPLES"]
fn real_documents_are_read_and_damaged_copies_survived() {
    let samples = PathBuf::from(std::env::var("HUSH_DOCUMENT_SAMPLES").expect("HUSH_DOCUMENT_SAMPLES"));
    let scan = import::scan(&samples).unwrap();
    for rel in &scan.files {
        let started = std::time::Instant::now();
        let result = import::prepare(&samples, rel, &[]);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match &result {
            Ok(p) => println!("{}: {} characters, {} warnings, {ms:.0} ms", rel.display(), p.body.chars().count(), p.warnings.len()),
            Err(e) => println!("{}: {e} ({ms:.0} ms)", rel.display()),
        }
        no_panic(result);
        let bytes = fs::read(samples.join(rel)).unwrap();
        let name = format!("cut.{}", rel.extension().unwrap_or_default().to_string_lossy());
        let dir = tempfile::tempdir().unwrap();
        let mut slowest = 0f64;
        let mut damaged = |bytes: &[u8]| {
            fs::write(dir.path().join(&name), bytes).unwrap();
            let started = std::time::Instant::now();
            no_panic(import::prepare(dir.path(), Path::new(&name), &[]));
            slowest = slowest.max(started.elapsed().as_secs_f64());
        };
        for end in (0..bytes.len()).step_by(bytes.len() / 150 + 1) {
            damaged(&bytes[..end]);
        }
        for at in (0..bytes.len()).step_by(bytes.len() / 400 + 1) {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            damaged(&bad);
        }
        println!("    damaged copies: slowest {slowest:.2} s");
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
