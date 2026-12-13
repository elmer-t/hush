//! Where an imported note came from: every note names the file it was imported from
//! (`imported_from`) and the reader that made it (`imported_as`).

mod common;

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use hush_lib::db::SearchQuery;
use hush_lib::import::{self, IMPORTED_AS_KEY, IMPORTED_FROM_KEY};
use hush_lib::markdown;
use hush_lib::session::Session;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import");

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(FIXTURES).join(name)).unwrap()
}

/// What a note says about where it came from: the values of `imported_from` and of
/// `imported_as`, read back from its frontmatter as the vault reads them.
fn origin(body: &str) -> (Vec<String>, Vec<String>) {
    let attributes = markdown::parse(body).attributes;
    let values = |key: &str| attributes.iter().filter(|(k, _)| k == key).map(|(_, v)| v.clone()).collect();
    (values(IMPORTED_FROM_KEY), values(IMPORTED_AS_KEY))
}

/// The origin of every note `name` in `folder` gives, by the path the report shows.
fn origins(folder: &Path, name: &str) -> Vec<(String, Vec<String>, String)> {
    import::prepare_entries(folder, Path::new(name), &[])
        .entries
        .into_iter()
        .filter_map(|e| {
            let (from, route) = origin(&e.result.ok()?.body);
            assert_eq!(route.len(), 1, "one route on {}", e.rel.display());
            Some((e.rel.to_string_lossy().replace('\\', "/"), from, route[0].clone()))
        })
        .collect()
}

/// The route of the one note `name` in `folder` gives, after a check of its file name.
fn route(folder: &Path, name: &str) -> String {
    let mut notes = origins(folder, name);
    assert_eq!(notes.len(), 1, "{name}: {notes:?}");
    let (_, from, route) = notes.remove(0);
    assert_eq!(from, [Path::new(name).file_name().unwrap().to_string_lossy()], "{name}");
    route
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn every_route_has_its_own_value() {
    let scratch = tempfile::tempdir().unwrap();
    let texts: [(&str, &[u8], &str); 5] = [
        ("note.md", b"# Harbour\n\nThe ferry was late.\n", "markdown"),
        ("note.txt", b"The ferry was late.\n", "text"),
        ("page.html", b"<html><body><p>The ferry was late.</p></body></html>", "html"),
        ("letter.rtf", br"{\rtf1\ansi Dear Jan,\par the ferry was late.}", "rtf"),
        ("addresses.csv", b"name,town\nJan,Harlingen\n", "code"),
    ];
    for (name, bytes, expected) in texts {
        std::fs::write(scratch.path().join(name), bytes).unwrap();
        assert_eq!(route(scratch.path(), name), expected, "{name}");
    }

    let fixtures = [
        ("office/ferry-libreoffice.docx", "docx"),
        ("office/ferry-libreoffice.odt", "odt"),
        ("word/ferry-libreoffice.doc", "word"),
        ("word/poi-simple.doc", "word"),
        ("word/poi-Word6.doc", "word-6-95"),
        ("word/poi-Word95.doc", "word-6-95"),
        ("pdf/report-libreoffice.pdf", "pdf"),
        ("mail/Ferry times.eml", "mail"),
        ("mail/post.nws", "mail"),
        ("mail/harbour.mht", "web-archive"),
        ("ansi/welcome.ans", "dos-text"),
        ("kindle/harbour-palmdoc.pdb", "palm"),
        ("salvage/tika-wordperfect51.wpd", "salvage-wordperfect"),
        ("salvage/harbour-office.wri", "salvage-write"),
        ("salvage/poi-word2.doc", "salvage-word2"),
        ("salvage/harbour-office.wps", "salvage-ole"),
    ];
    for (name, expected) in fixtures {
        assert_eq!(route(Path::new(FIXTURES), name), expected, "{name}");
    }
}

#[test]
fn the_route_goes_by_the_content_and_not_by_the_extension() {
    let scratch = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(scratch.path().join(name), bytes).unwrap();
    write("rich.doc", br"{\rtf1\ansi Dear Jan,\par the ferry was late again.}");
    write("plain.doc", b"Dear Jan,\r\n\r\nThe ferry was late again.\r\n");
    write("page.doc", b"<html><body><p>Dear Jan, the ferry was late again.</p></body></html>");
    write("real.doc", &fixture("word/ferry-libreoffice.doc"));
    write("old.doc", &fixture("salvage/poi-word2.doc"));
    let routes: Vec<String> =
        ["rich.doc", "plain.doc", "page.doc", "real.doc", "old.doc"].iter().map(|name| route(scratch.path(), name)).collect();
    assert_eq!(routes, ["rtf", "text", "html", "word", "salvage-word2"]);
}

#[test]
fn a_chapter_names_its_book_and_the_reader_of_the_book() {
    for (book, expected) in [
        ("epub/harbour-epub3.epub", "epub"),
        ("epub/harbour-epub2.epub", "epub"),
        ("kindle/harbour.mobi", "mobipocket"),
        ("kindle/harbour.azw3", "kf8"),
    ] {
        let file = Path::new(book).file_name().unwrap().to_string_lossy().into_owned();
        let notes = origins(Path::new(FIXTURES), book);
        assert!(notes.len() > 1, "{book} is a folder of chapters");
        for (note, from, route) in notes {
            assert_eq!(from, [file.clone()], "{note}");
            assert_eq!(route, expected, "{note}");
        }
    }
}

#[test]
fn a_file_out_of_an_archive_names_the_archive_and_itself() {
    let scratch = tempfile::tempdir().unwrap();
    let inner = zip_of(&[("deep/note.md", b"# Deep\n\nIn an archive in an archive.\n")]);
    let outer = zip_of(&[
        ("letters/letter to Jan.rtf", br"{\rtf1\ansi Dear Jan,\par the ferry was late.}"),
        ("letters/old.doc", &fixture("salvage/poi-word2.doc")),
        ("more.zip", &inner),
        ("books/harbour.epub", &fixture("epub/harbour-epub3.epub")),
        ("packed.txt.gz", &fixture("archive/notes.txt.gz")),
        ("letters/ferry.docx", &fixture("office/ferry-libreoffice.docx")),
        ("books/harbour-palmdoc.pdb", &fixture("kindle/harbour-palmdoc.pdb")),
        ("zz last.txt", b"The ferry was late.\n"),
    ]);
    std::fs::write(scratch.path().join("Old letters.zip"), outer).unwrap();
    std::fs::write(scratch.path().join("notes.txt.gz"), fixture("archive/notes.txt.gz")).unwrap();
    // A book behind an archive's name is still that one file.
    std::fs::write(scratch.path().join("book.zip"), fixture("epub/harbour-epub3.epub")).unwrap();

    let strings = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let notes = origins(scratch.path(), "Old letters.zip");
    let of = |note: &str| {
        let found = notes.iter().find(|(rel, ..)| rel == note).unwrap_or_else(|| panic!("{note} in {notes:?}"));
        (found.1.clone(), found.2.as_str())
    };
    assert_eq!(of("Old letters/letters/letter to Jan.rtf"), (strings(&["Old letters.zip", "letter to Jan.rtf"]), "rtf"));
    assert_eq!(of("Old letters/letters/old.doc"), (strings(&["Old letters.zip", "old.doc"]), "salvage-word2"));
    assert_eq!(of("Old letters/more/deep/note.md"), (strings(&["Old letters.zip", "more.zip", "note.md"]), "markdown"));
    assert_eq!(of("Old letters/packed.txt"), (strings(&["Old letters.zip", "packed.txt.gz", "packed.txt"]), "text"));
    let chapters: Vec<_> = notes.iter().filter(|(rel, ..)| rel.starts_with("Old letters/books/harbour/")).collect();
    assert!(chapters.len() > 1, "{notes:?}");
    for (rel, from, route) in chapters {
        assert_eq!((from, route.as_str()), (&strings(&["Old letters.zip", "harbour.epub"]), "epub"), "{rel}");
    }
    assert_eq!(of("Old letters/letters/ferry.docx"), (strings(&["Old letters.zip", "ferry.docx"]), "docx"));
    assert_eq!(of("Old letters/books/harbour-palmdoc.pdb"), (strings(&["Old letters.zip", "harbour-palmdoc.pdb"]), "palm"));
    // After the archive inside it, a file is again in the outer archive only.
    assert_eq!(of("Old letters/zz last.txt"), (strings(&["Old letters.zip", "zz last.txt"]), "text"));

    assert_eq!(origins(scratch.path(), "notes.txt.gz"), [("notes.txt".into(), strings(&["notes.txt.gz", "notes.txt"]), "text".into())]);
    for (rel, from, route) in origins(scratch.path(), "book.zip") {
        assert_eq!((from, route.as_str()), (strings(&["book.zip"]), "epub"), "{rel}");
    }
}

#[test]
fn neither_a_rule_nor_the_file_changes_where_a_note_came_from() {
    use hush_lib::import::rules::{Rule, Source, Target};
    let rule = |key: &str| {
        Rule {
            name: key.into(),
            enabled: true,
            source: Source::FileName,
            lines: 0,
            pattern: "^(harbour)".into(),
            target: Target::Attribute(key.into()),
            map: Vec::new(),
            strip: false,
        }
        .compile()
        .unwrap()
    };
    let rules = [rule(IMPORTED_FROM_KEY), rule(IMPORTED_AS_KEY), rule("mood")];
    let scratch = tempfile::tempdir().unwrap();
    // The file says it came from somewhere else, as a note exported from a vault does.
    let own = "---\nImported_From: [backup.zip, old name.doc]\nimported_as: word\nkept: yes\n---\nThe ferry was late.\n";
    std::fs::write(scratch.path().join("harbour notes.md"), own).unwrap();
    std::fs::write(scratch.path().join("harbour letter.rtf"), br"{\rtf1\ansi Dear Jan,\par the ferry was late.}").unwrap();
    std::fs::write(scratch.path().join("harbour mail.eml"), fixture("mail/Ferry times.eml")).unwrap();

    for (name, expected) in [("harbour notes.md", "markdown"), ("harbour letter.rtf", "rtf"), ("harbour mail.eml", "mail")] {
        let note = import::prepare(scratch.path(), Path::new(name), &rules).unwrap();
        assert_eq!(origin(&note.body), (vec![name.to_string()], vec![expected.to_string()]), "{}", note.body);
        assert!(note.body.contains("mood: harbour"), "the rules did run: {}", note.body);
        assert!(!note.body.contains("backup.zip"), "{}", note.body);
    }
    let note = import::prepare(scratch.path(), Path::new("harbour notes.md"), &rules).unwrap();
    assert!(note.body.contains("kept: yes"), "{}", note.body);

    // Written with quotes it is the same key: twice in the frontmatter, none would be read.
    let quoted = "---\n\"imported_from\": elsewhere.doc\n'imported_as': word\nkept: yes\n---\nThe ferry was late.\n";
    std::fs::write(scratch.path().join("quoted.md"), quoted).unwrap();
    let note = import::prepare(scratch.path(), Path::new("quoted.md"), &[]).unwrap();
    assert_eq!(origin(&note.body), (vec!["quoted.md".to_string()], vec!["markdown".to_string()]), "{}", note.body);
    assert!(markdown::frontmatter_is_valid(markdown::split_frontmatter(&note.body).unwrap().0), "{}", note.body);
}

#[test]
fn text_that_starts_with_a_line_of_dashes_is_not_taken_for_frontmatter() {
    let scratch = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(scratch.path().join(name), bytes).unwrap();
    write("page.html", b"<html><body><hr><p>Above the second line.</p><hr><p>Below it.</p></body></html>");
    write("dashes.html", b"<html><body><p>---</p><p>Above the second line.</p><p>---</p><p>Below it.</p></body></html>");
    write("letter.rtf", br"{\rtf1\ansi ---\par Above the second line.\par ---\par Below it.}");
    for (name, expected) in [("page.html", "html"), ("dashes.html", "html"), ("letter.rtf", "rtf")] {
        let note = import::prepare(scratch.path(), Path::new(name), &[]).unwrap();
        assert_eq!(origin(&note.body), (vec![name.to_string()], vec![expected.to_string()]), "{}", note.body);
        let (yaml, end) = markdown::split_frontmatter(&note.body).unwrap();
        assert!(!yaml.contains("Above"), "{}", note.body);
        assert!(note.body[end..].contains("Above the second line.") && note.body[end..].contains("Below it."), "{}", note.body);
    }
}

#[test]
fn a_file_name_is_kept_as_it_is_and_never_with_a_path() {
    let scratch = tempfile::tempdir().unwrap();
    let names = [
        "Brief (concept) #2 [Jan].txt",
        "re: ferry, again.txt",
        "- dash first.md",
        "'quoted' \"name\".txt",
        "true",
        "00012",
        "007.txt",
        "0x10",
        "+5",
        "1e3",
        "2004-03-12",
        "café Ünïcode ✓.txt",
        "no extension",
        "Two.Dots.TXT",
    ];
    std::fs::create_dir_all(scratch.path().join("deep/er")).unwrap();
    for name in names {
        std::fs::write(scratch.path().join("deep/er").join(name), "The ferry was late.\n").unwrap();
        let note = import::prepare(scratch.path(), &Path::new("deep/er").join(name), &[]).unwrap();
        assert_eq!(origin(&note.body).0, [name], "{}", note.body);
        assert!(markdown::frontmatter_is_valid(markdown::split_frontmatter(&note.body).unwrap().0), "{}", note.body);
        // Not the folder it was in, and nothing of the folder the import was started on.
        let root = scratch.path().to_string_lossy();
        assert!(!note.body.contains("deep/") && !note.body.contains(root.as_ref()), "{}", note.body);
    }

    // The spaces around a name are part of it.
    std::fs::write(scratch.path().join(" spaced .txt"), "The ferry was late.\n").unwrap();
    let note = import::prepare(scratch.path(), Path::new(" spaced .txt"), &[]).unwrap();
    assert!(note.body.contains("\nimported_from: \" spaced .txt\"\n"), "{}", note.body);

    // A name out of an archive can hold what no file system gives: the note stays readable.
    let odd = zip_of(&[("tab\there\u{1}.txt", b"The ferry was late.\n"), ("line\nbreak.txt", b"The ferry was late.\n")]);
    std::fs::write(scratch.path().join("odd.zip"), odd).unwrap();
    let file = import::prepare_entries(scratch.path(), Path::new("odd.zip"), &[]);
    let bodies: Vec<String> = file.entries.into_iter().filter_map(|e| e.result.ok()).map(|p| p.body).collect();
    assert_eq!(bodies.len(), 2);
    for body in bodies {
        assert!(markdown::frontmatter_is_valid(markdown::split_frontmatter(&body).unwrap().0), "{body}");
        let (from, _) = origin(&body);
        assert!(from == ["odd.zip", "tab here .txt"] || from == ["odd.zip", "line break.txt"], "{from:?}");
    }
}

#[test]
fn imported_notes_are_found_by_their_route_and_their_file() {
    let (dir, vault) = common::vault();
    let session = Session::default();
    session.unlock(vault, dir.path().join("vault.hush")).unwrap();
    let source = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(source.path().join(name), bytes).unwrap();
    write("rich.doc", br"{\rtf1\ansi Dear Jan,\par the ferry was late again.}");
    write("real.doc", &fixture("word/ferry-libreoffice.doc"));
    write("note.md", b"The ferry was late.\n");
    write("letters.zip", &zip_of(&[("a.txt", b"The ferry was late.\n"), ("b.txt", b"The ferry was on time.\n")]));

    let preview = import::run(&session, source.path(), "", true, &AtomicBool::new(false), |_| {}).unwrap();
    // The preview shows the note as it will be written, origin included.
    assert!(preview.samples.iter().any(|s| s.after.contains("imported_as: rtf")), "{:?}", preview.samples);
    let report = import::run(&session, source.path(), "", false, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(report.imported, 5);

    session
        .with_vault(|v| {
            let titles = |key: &str, value: &str| {
                let q = SearchQuery { attributes: vec![(key.into(), value.into())], ..Default::default() };
                let mut titles: Vec<String> = v.search(&q)?.into_iter().map(|h| h.note.title).collect();
                titles.sort();
                Ok::<_, hush_lib::db::Error>(titles)
            };
            assert_eq!(titles(IMPORTED_AS_KEY, "rtf")?, ["rich"]);
            assert_eq!(titles(IMPORTED_AS_KEY, "word")?, ["real"]);
            assert_eq!(titles(IMPORTED_AS_KEY, "text")?, ["a", "b"]);
            assert_eq!(titles(IMPORTED_FROM_KEY, "real.doc")?, ["real"]);
            assert_eq!(titles(IMPORTED_FROM_KEY, "letters.zip")?, ["a", "b"], "every note out of one archive");
            assert_eq!(titles(IMPORTED_FROM_KEY, "b.txt")?, ["b"]);
            Ok(())
        })
        .unwrap();
}
