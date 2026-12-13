mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

use hush_lib::db::{Resolution, SearchQuery, Vault};
use hush_lib::import::rules::{Rule, Source, Target};
use hush_lib::import::{self, ImportReport, PrepareError};
use hush_lib::session::{Session, SessionError};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/vault");
/// 2010-01-01T00:00:00Z: every fixture copy gets this mtime, so dates that fall back to it are stable.
const MTIME: u64 = 1_262_304_000;

/// A copy of the fixture vault with fixed modification times.
fn fixture() -> tempfile::TempDir {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
                let file = fs::File::options().write(true).open(&target).unwrap();
                file.set_modified(UNIX_EPOCH + Duration::from_secs(MTIME)).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(Path::new(FIXTURE), dir.path());
    dir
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

fn date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).unwrap().format("%Y-%m-%d %H:%M UTC").to_string()
}

fn titles(vault: &Vault, q: SearchQuery) -> Vec<String> {
    let mut t: Vec<String> = vault.search(&q).unwrap().into_iter().map(|h| h.note.title).collect();
    t.sort();
    t
}

fn render(report: &ImportReport) -> String {
    let mut out = format!(
        "files: {}\nimported: {}\nwarnings: {}\ncancelled: {}\n",
        report.files, report.imported, report.warning_count, report.cancelled
    );
    for u in &report.unsupported {
        out += &format!("not imported {}: {}\n", u.format, u.count);
    }
    for s in &report.skipped {
        out += &format!("skipped {}: {}\n", s.path, s.message);
    }
    for w in &report.warnings {
        out += &format!("warning {}: {}\n", w.path, w.message);
    }
    for l in &report.ambiguous_links {
        out += &format!("ambiguous link in {}: [[{}]]\n", l.note, l.target);
    }
    out
}

#[test]
fn fixture_files_are_cleaned() {
    let source = fixture();
    let rules: Vec<_> = Rule::defaults().iter().map(|r| r.compile().unwrap()).collect();
    let scan = import::scan(source.path()).unwrap();
    assert_eq!(scan.files.len(), 29, "hidden files are left out");
    assert_eq!(scan.page_assets, 2, "ferry_files/ belongs to ferry.html");
    let mut unsupported = Vec::new();
    for rel in &scan.files {
        let p = match import::prepare(source.path(), rel, &rules) {
            Ok(p) => p,
            Err(PrepareError::Unsupported | PrepareError::UnsupportedDocument(_)) => {
                unsupported.push(rel.to_string_lossy().replace('\\', "/"));
                continue;
            }
            // The scanned PDF: a document that is read and has no text.
            Err(PrepareError::Unreadable(reason)) if reason == "no text, scanned pages" => continue,
            Err(e) => panic!("{}: {e}", rel.display()),
        };
        let mut out = format!(
            "folder: {}\ntitle: {}\ncreated: {} ({:?})\nupdated: {}\n",
            p.folder,
            p.title,
            date(p.created_at),
            p.created_from,
            date(p.updated_at)
        );
        for w in &p.warnings {
            out += &format!("warning: {w}\n");
        }
        out += "-----\n";
        out += &p.body;
        let name: String = p.path.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        insta::assert_snapshot!(name, out);
    }
    assert_eq!(
        unsupported,
        ["archive/docs/fake.txt", "attachments/photo.png"]
    );
}

#[test]
fn page_folders_with_documents_are_imported() {
    let source = tempfile::tempdir().unwrap();
    for file in [
        "Arc.htm",
        "Arc_files/sitter.html",
        "Arc_files/PandP.jpg",
        "Arc_files/more/jamie.html",
        "page.html",
        "page_files/style.css",
        "page_files/logo.gif",
    ] {
        let path = source.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "<html><body>text</body></html>").unwrap();
    }
    let scan = import::scan(source.path()).unwrap();
    let files: Vec<String> = scan.files.iter().map(|f| f.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(
        files,
        ["Arc.htm", "Arc_files/PandP.jpg", "Arc_files/more/jamie.html", "Arc_files/sitter.html", "page.html"]
    );
    assert_eq!(scan.page_assets, 2, "page_files/ only holds the page's styles and images");
}

#[test]
fn system_and_code_files_are_ignored_and_counted() {
    let source = tempfile::tempdir().unwrap();
    for file in [
        "note.txt",
        "site.css",
        "app.js",
        "tools/setup.ini",
        "tools/data.csv",
        "Web.html",
        "Web_files/a.css",
        // A `_files` folder that holds documents is an ordinary folder.
        "Arc.htm",
        "Arc_files/letter.txt",
        "Arc_files/print.css",
    ] {
        let path = source.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "body { color: red }").unwrap();
    }
    let scan = import::scan(source.path()).unwrap();
    let files: Vec<String> = scan.files.iter().map(|f| f.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(files, ["Arc.htm", "Arc_files/letter.txt", "Web.html", "note.txt", "tools/data.csv"]);
    assert_eq!((scan.ignored, scan.page_assets), (4, 1), "a page's own stylesheet stays a page asset");

    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), true);
    assert_eq!((report.files, report.imported, report.ignored), (10, 5, 4));
    assert_eq!(report.skipped_count, 0, "ignored files are not listed one by one");
    assert_eq!(report.unsupported, vec![import::FormatCount { format: "web page assets".into(), count: 1 }]);
    let report = run(&session, source.path(), false);
    assert_eq!((report.imported, report.ignored), (5, 4));
    session.with_vault(|v| Ok(assert_eq!(titles(v, SearchQuery::default()), ["Arc", "Web", "data", "letter", "note"]))).unwrap();
}

#[test]
fn documents_are_judged_by_content_before_extension() {
    let source = tempfile::tempdir().unwrap();
    // A binary Word format without a reader (Word 2), and without text to salvage.
    let word2 = b"\xDB\xA5\x2D\x00";
    let files: [(&str, Vec<u8>); 7] = [
        ("rich.doc", br"{\rtf1\ansi\deff0 Dear Jan,\par the ferry was \b late\b0  again.}".to_vec()),
        ("plain.doc", b"Dear Jan,\r\n\r\nThe ferry was late again.\r\n".to_vec()),
        ("page.wps", b"<html><body><p>Works export</p></body></html>".to_vec()),
        ("real.doc", [word2.as_slice(), &[0u8; 600]].concat()),
        ("real 2.doc", [word2.as_slice(), &[0u8; 600]].concat()),
        ("sheet.wps", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 a Works file".to_vec()),
        ("empty.doc", Vec::new()),
    ];
    for (name, bytes) in files {
        fs::write(source.path().join(name), bytes).unwrap();
    }
    let rules: Vec<_> = Rule::defaults().iter().map(|r| r.compile().unwrap()).collect();
    let rich = import::prepare(source.path(), Path::new("rich.doc"), &rules).unwrap();
    assert_eq!(rich.title, "rich");
    assert!(rich.body.contains("the ferry was late again."), "{}", rich.body);
    assert!(!rich.body.contains("rtf1"), "{}", rich.body);
    let plain = import::prepare(source.path(), Path::new("plain.doc"), &rules).unwrap();
    assert!(plain.body.contains("The ferry was late again."), "{}", plain.body);
    let real = import::prepare(source.path(), Path::new("real.doc"), &rules).unwrap_err();
    assert_eq!(real.to_string(), "Word 2 document: no reader for this format, and too little readable text in it to salvage");

    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), false);
    assert_eq!(report.imported, 3, "{}", render(&report));
    assert_eq!(
        report.unsupported,
        vec![
            // An empty file: no signature, nothing to salvage.
            import::FormatCount { format: "unrecognised .doc document".into(), count: 1 },
        ]
    );
    // Documents whose text was looked for and not found are listed with the reason.
    let skipped: Vec<&str> = report.skipped.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(skipped, ["real 2.doc", "real.doc", "sheet.wps"]);
    session.with_vault(|v| Ok(assert_eq!(titles(v, SearchQuery::default()), ["page", "plain", "rich"]))).unwrap();
}

#[test]
fn a_large_binary_document_is_not_read_whole() {
    let source = tempfile::tempdir().unwrap();
    // A document without a reader is searched for text up to the source cap, not
    // beyond: there it is turned down on its first bytes.
    let mut works = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
    works.resize(import::MAX_TEXT_BYTES as usize + 1, 0);
    fs::write(source.path().join("big.wri"), &works).unwrap();
    let huge = fs::File::create(source.path().join("huge.wri")).unwrap();
    std::io::Write::write_all(&mut &huge, &works[..8]).unwrap();
    huge.set_len(101 * 1024 * 1024).unwrap();
    drop(huge);
    fs::write(source.path().join("big.doc"), "line\n".repeat(import::MAX_TEXT_BYTES as usize / 5 + 1)).unwrap();
    // A PDF has a reader, which wants the file whole: up to the source cap, not beyond.
    // The file is sparse, so it takes no room on disk.
    let pdf = fs::File::create(source.path().join("big.pdf")).unwrap();
    std::io::Write::write_all(&mut &pdf, b"%PDF-1.4\n").unwrap();
    pdf.set_len(101 * 1024 * 1024).unwrap();
    drop(pdf);
    let rules = [];
    let e = import::prepare(source.path(), Path::new("big.wri"), &rules).unwrap_err();
    assert_eq!(e.to_string(), "Office document: no reader for this format, and too little readable text in it to salvage");
    let e = import::prepare(source.path(), Path::new("huge.wri"), &rules).unwrap_err();
    assert_eq!(e.to_string(), "source file too large to read (101 MB; documents up to 100 MB are read)");
    // An OLE file behind a name that is no document's is counted on its first bytes.
    fs::rename(source.path().join("huge.wri"), source.path().join("huge.bak")).unwrap();
    let e = import::prepare(source.path(), Path::new("huge.bak"), &rules).unwrap_err();
    assert!(matches!(e, PrepareError::UnsupportedDocument(ref k) if k == "Office document"), "{e}");
    let e = import::prepare(source.path(), Path::new("big.doc"), &rules).unwrap_err();
    assert!(matches!(e, PrepareError::TooLarge(_)), "{e}");
    let e = import::prepare(source.path(), Path::new("big.pdf"), &rules).unwrap_err();
    assert_eq!(e.to_string(), "source file too large to read (101 MB; documents up to 100 MB are read)");
}

#[test]
fn import_into_vault() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), false);
    insta::assert_snapshot!(render(&report));

    session
        .with_vault(|v| {
            let tag = |t: &str| SearchQuery { tags: vec![t.into()], ..Default::default() };
            assert_eq!(
                titles(v, tag("journal")),
                ["2004-03-12 Morning walk", "2004-04-01 Rain", "2005-01-02 New year"],
                "label codes in file names become tags and are stripped from the title"
            );
            assert_eq!(titles(v, tag("dream")), ["2004-03-14 Flying"]);
            let jan = SearchQuery { author: Some("Jan de Vries".into()), ..Default::default() };
            assert_eq!(titles(v, jan).len(), 3);
            let email = SearchQuery {
                attributes: vec![("author_email".into(), "jan@example.org".into())],
                ..Default::default()
            };
            assert_eq!(titles(v, email).len(), 4);
            let topic = SearchQuery { topic: Some("archive".into()), ..Default::default() };
            assert_eq!(titles(v, topic).len(), 13, "topic defaults to the top-level folder");
            let letters = SearchQuery { folder: Some("archive/letters".into()), ..Default::default() };
            assert!(titles(v, letters).contains(&"letter to Jan (txt)".to_string()), "same-name files are kept apart");
            let cafe = SearchQuery { text: "café".into(), ..Default::default() };
            assert_eq!(titles(v, cafe).len(), 4, "read from Windows-1252 text and HTML, UTF-16 and RTF");
            let text = SearchQuery { text: "herons".into(), ..Default::default() };
            assert_eq!(titles(v, text), ["2004-03-12 Morning walk", "Notes"]);
            assert!(matches!(v.resolve_link("2004-03-12 Morning walk")?, Resolution::Unique(_)));
            Ok(())
        })
        .unwrap();
}

#[test]
fn dry_run_writes_nothing_and_predicts_the_import() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let dry = run(&session, source.path(), true);
    assert!(dry.dry_run);
    assert!(!dry.samples.is_empty());
    assert!(dry.samples.iter().all(|s| s.before != s.after));
    assert!(dry.ambiguous_links.is_empty(), "links are only resolved after a real import");
    assert!(session.with_vault(|v| v.search(&SearchQuery::default())).unwrap().is_empty());

    let real = run(&session, source.path(), false);
    assert_eq!(dry.imported, real.imported);
    assert_eq!(dry.warnings, real.warnings);
    assert!(real.samples.is_empty());
}

#[test]
fn reimport_skips_existing_notes() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let first = run(&session, source.path(), false);
    let second = run(&session, source.path(), false);
    assert_eq!(second.imported, 0);
    assert_eq!(second.skipped.len(), first.imported + first.skipped.len());
    assert_eq!(second.skipped_count, second.skipped.len());
    assert_eq!(second.folder_count, second.folders.len());
    let dry = run(&session, source.path(), true);
    assert_eq!(dry.skipped, second.skipped);
}

#[test]
fn cancel_stops_before_the_next_batch() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let report = import::run(&session, source.path(), "", false, &AtomicBool::new(true), |_| {}).unwrap();
    assert!(report.cancelled);
    assert_eq!(report.imported, 0);
}

#[test]
fn progress_is_reported() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let mut seen = Vec::new();
    import::run(&session, source.path(), "", false, &AtomicBool::new(false), |p| seen.push((p.done, p.total))).unwrap();
    assert_eq!(seen.first(), Some(&(0, 29)));
    assert_eq!(seen.last(), Some(&(29, 29)));
}

#[test]
fn locked_vault_stops_the_import() {
    let source = fixture();
    let (_dir, session) = unlocked();
    session.lock();
    let err = import::run(&session, source.path(), "", false, &AtomicBool::new(false), |_| {}).unwrap_err();
    assert!(matches!(err, import::ImportError::Session(SessionError::Locked)), "{err}");
}

#[test]
fn source_folder_is_not_modified() {
    fn listing(dir: &Path, out: &mut BTreeMap<String, (Vec<u8>, std::time::SystemTime)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                listing(&path, out);
            } else {
                let modified = fs::metadata(&path).unwrap().modified().unwrap();
                out.insert(path.display().to_string(), (fs::read(&path).unwrap(), modified));
            }
        }
    }
    let source = fixture();
    let (_dir, session) = unlocked();
    let mut before = BTreeMap::new();
    listing(source.path(), &mut before);
    run(&session, source.path(), true);
    run(&session, source.path(), false);
    let mut after = BTreeMap::new();
    listing(source.path(), &mut after);
    assert!(before == after);
}

#[test]
fn missing_source_folder_is_an_error() {
    let (_dir, session) = unlocked();
    let missing = Path::new(FIXTURE).join("does-not-exist");
    assert!(import::run(&session, &missing, "", true, &AtomicBool::new(false), |_| {}).is_err());
}

#[test]
fn rules_are_stored_in_the_vault() {
    let (dir, mut vault) = common::vault();
    assert_eq!(vault.import_rules().unwrap(), Rule::defaults());

    let rule = Rule {
        name: "Mood".into(),
        enabled: true,
        source: Source::Body,
        lines: 0,
        pattern: r"^Mood: (\w+)$".into(),
        target: Target::Attribute("mood".into()),
        map: vec![("ok".into(), "fine".into())],
        strip: true,
    };
    vault.set_import_rules(std::slice::from_ref(&rule)).unwrap();
    assert_eq!(vault.import_rules().unwrap(), std::slice::from_ref(&rule));

    let bad = Rule { pattern: "(unclosed".into(), ..rule.clone() };
    assert!(vault.set_import_rules(&[bad]).is_err());
    assert_eq!(vault.import_rules().unwrap(), std::slice::from_ref(&rule), "a rejected save changes nothing");

    vault.close().unwrap();
    let vault = Vault::open(&dir.path().join("vault.hush"), common::PASS).unwrap();
    assert_eq!(vault.import_rules().unwrap(), [rule]);
}


#[test]
fn import_stops_if_another_vault_is_unlocked() {
    let source = fixture();
    let (dir, session) = unlocked();
    let other = dir.path().join("other.hush");
    Vault::create(&other, common::PASS).unwrap().close().unwrap();
    let result = import::run(&session, source.path(), "", false, &AtomicBool::new(false), |p| {
        if p.done == 0 {
            session.unlock(Vault::open(&other, common::PASS).unwrap(), other.clone()).unwrap();
        }
    });
    assert!(matches!(result, Err(import::ImportError::Session(SessionError::Locked))));
    assert!(session.with_vault(|v| v.search(&SearchQuery::default())).unwrap().is_empty());
}

fn run_into(session: &Session, source: &Path, target: &str, dry_run: bool) -> ImportReport {
    import::run(session, source, target, dry_run, &AtomicBool::new(false), |_| {}).unwrap()
}

#[test]
fn target_folder_is_suggested_from_the_source_name() {
    assert_eq!(import::suggest_target(r"D:\Archive\OldVault"), "OldVault");
    assert_eq!(import::suggest_target(r"D:\Archive\OldVault\"), "OldVault");
    assert_eq!(import::suggest_target("/home/me/Old Vault/"), "Old Vault");
    assert_eq!(import::suggest_target(r"D:\"), "", "a drive root suggests the vault root");
    assert_eq!(import::suggest_target(""), "");
}

#[test]
fn import_under_a_target_folder() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let dry = run_into(&session, source.path(), " OldVault/ ", true);
    assert_eq!(dry.target, "OldVault");
    assert_eq!(dry.existing_in_target, 0);
    assert!(dry.folders.iter().all(|f| f.folder == "OldVault" || f.folder.starts_with("OldVault/")));
    assert!(dry.samples.iter().all(|s| s.folder.starts_with("OldVault")));
    let real = run_into(&session, source.path(), "OldVault", false);
    assert_eq!(dry.folders, real.folders, "the preview shows the final folders");

    // Folders are prefixed; topics stay the top-level folder relative to the source,
    // and a file in the source root gets none.
    let notes = session.with_vault(|v| v.search(&SearchQuery { limit: Some(1000), ..Default::default() })).unwrap();
    let mut out: Vec<String> = notes
        .iter()
        .map(|h| format!("{}/{} topic={}", h.note.folder, h.note.title, h.note.topic.as_deref().unwrap_or("-")))
        .collect();
    out.sort();
    let mut folders = String::new();
    for f in &real.folders {
        folders += &format!("{} ({})\n", f.folder, f.count);
    }
    insta::assert_snapshot!(format!("{folders}-----\n{}", out.join("\n")));
    assert!(out.contains(&"OldVault/README topic=-".to_string()));
}

#[test]
fn import_into_an_existing_target_reports_the_merge() {
    let source = fixture();
    let (_dir, session) = unlocked();
    let first = run_into(&session, source.path(), "OldVault", false);
    assert_eq!(first.already_exist, 0);

    let dry = run_into(&session, source.path(), "OldVault", true);
    assert_eq!(dry.existing_in_target, first.imported);
    assert_eq!(dry.imported, 0);
    assert_eq!(dry.already_exist, first.imported, "every note would be skipped as already there");

    let elsewhere = run_into(&session, source.path(), "Other", true);
    assert_eq!(elsewhere.existing_in_target, 0);
    assert_eq!(elsewhere.already_exist, 0);
    assert_eq!(elsewhere.imported, first.imported);

    let root = run_into(&session, source.path(), "", true);
    assert_eq!(root.existing_in_target, 0, "the vault root is not a merge target");
    session
        .with_vault(|v| {
            assert_eq!(v.count_in_folder("OldVault")?, first.imported);
            assert_eq!(v.count_in_folder("OldVault/journal")?, 6);
            assert_eq!(v.count_in_folder("OldVaul")?, 0, "a prefix of a folder name is another folder");
            Ok(())
        })
        .unwrap();
}

#[test]
fn oversized_files_are_skipped_or_unsupported_by_content() {
    let source = tempfile::tempdir().unwrap();
    let big = import::MAX_TEXT_BYTES as usize + 1;
    fs::write(source.path().join("log.txt"), "line\n".repeat(big / 5 + 1)).unwrap();
    let mut binary = vec![b'x'; big];
    binary[10] = 0;
    fs::write(source.path().join("dump.txt"), binary).unwrap();
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), true);
    assert_eq!(report.imported, 0);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].path, "log.txt");
    assert!(report.skipped[0].message.starts_with("too large"), "{}", report.skipped[0].message);
    assert_eq!(report.unsupported, vec![import::FormatCount { format: ".txt".into(), count: 1 }]);
}

#[test]
fn notes_are_written_in_file_order_across_batches() {
    let source = tempfile::tempdir().unwrap();
    let files = import::BATCH_SIZE + 500;
    for i in 0..files {
        fs::write(source.path().join(format!("n{i:05}.txt")), format!("note {i}")).unwrap();
    }
    let (_dir, session) = unlocked();
    let mut seen = Vec::new();
    let report =
        import::run(&session, source.path(), "", false, &AtomicBool::new(false), |p| seen.push(p.done)).unwrap();
    assert_eq!(report.imported, files);
    assert_eq!(seen, vec![0, import::BATCH_SIZE, files]);
    let notes = session.with_vault(|v| v.folder_notes("", 0, files as u32)).unwrap();
    assert_eq!(notes.len(), files);
    assert!(notes.windows(2).all(|w| w[0].title < w[1].title && w[0].id < w[1].id));
}

/// #117: imported `mailto:` links, Markdown or HTML, keep the scheme and are found by it.
#[test]
fn imported_mailto_links_are_searchable() {
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("md.md"), "Reach me: [Email](mailto:xyz@somedomain.com)\n").unwrap();
    fs::write(source.path().join("txt.txt"), "Reach me: [Email](mailto:xyz@somedomain.com)\n").unwrap();
    fs::write(source.path().join("html.html"), "<p>Reach me: <a href=\"mailto:xyz@somedomain.com\">Email</a></p>")
        .unwrap();
    let (_dir, session) = unlocked();
    assert_eq!(run(&session, source.path(), false).imported, 3);
    session
        .with_vault(|v| {
            for note in v.folder_notes("", 0, 10)? {
                let body = v.note(note.id)?.body;
                assert!(body.contains("[Email](mailto:xyz@somedomain.com)"), "{}: {body:?}", note.title);
            }
            let q = SearchQuery { text: "mailto".into(), ..Default::default() };
            assert_eq!(titles(v, q), ["html", "md", "txt"]);
            Ok(())
        })
        .unwrap();
}

/// #150: a file whose frontmatter nests YAML aliases ("billion laughs") imports with
/// the usual warning, its body kept as written, instead of hanging the import.
#[test]
fn alias_bomb_frontmatter_imports_with_a_warning() {
    let mut yaml = "a0: &a0 [x,x,x,x,x,x,x,x,x,x]\n".to_string();
    for i in 1..9 {
        yaml += &format!("a{i}: &a{i} [{}]\n", vec![format!("*a{}", i - 1); 10].join(","));
    }
    let body = format!("---\nauthor: Ada\n{yaml}---\nBomb #kept\n");
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("bomb.md"), &body).unwrap();
    let (_dir, session) = unlocked();
    let report = run(&session, source.path(), false);
    assert_eq!(report.imported, 1);
    let messages: Vec<&str> = report.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(messages.iter().any(|m| m.contains("frontmatter is not valid YAML")), "{messages:?}");
    session
        .with_vault(|v| {
            let note = &v.folder_notes("", 0, 10)?[0];
            assert_eq!(note.title, "bomb");
            assert!(v.note(note.id)?.body.contains(&yaml), "frontmatter kept as written");
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_saved_page_with_a_query_string_name_imports_next_to_its_sibling() {
    // Site downloaders save `index.html?s=2&d=1` as `index.html#003Fs=2&d=1`.
    let source = tempfile::tempdir().unwrap();
    let folder = source.path().join("site");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("index.html"), "<html><body><p>First page</p></body></html>").unwrap();
    fs::write(folder.join("index.html#003Fs=2&d=1"), "<html><body><p>Second page</p></body></html>").unwrap();
    fs::write(folder.join("notes.txt"), "plain notes").unwrap();
    fs::write(folder.join("notes.t[1]"), "more notes").unwrap();
    let (_dir, session) = unlocked();

    let dry = run(&session, source.path(), true);
    let real = run(&session, source.path(), false);
    assert!(real.skipped.is_empty(), "{}", render(&real));
    assert_eq!(real.imported, 4);
    assert_eq!(dry.imported, real.imported);
    assert_eq!(dry.warnings, real.warnings, "the preview gives the same titles");
    let warning = |path: &str| real.warnings.iter().find(|w| w.path == path).map(|w| w.message.clone()).unwrap_or_default();
    assert_eq!(
        warning("site/index.html#003Fs=2&d=1"),
        "renamed to 'index (html?s=2&d=1)': another file in this folder has the same name"
    );
    session
        .with_vault(|v| {
            let site = titles(v, SearchQuery { folder: Some("site".into()), ..Default::default() });
            // Which of the two notes files is renamed depends on file order.
            assert!(site == ["index", "index (html?s=2&d=1)", "notes", "notes (t(1))"]
                || site == ["index", "index (html?s=2&d=1)", "notes", "notes (txt)"], "{site:?}");
            Ok(())
        })
        .unwrap();
}
