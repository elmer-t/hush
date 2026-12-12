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

/// The notes `prepare_entries` makes of `name` in `folder`, or the reason there are none.
fn prepared(folder: &Path, name: &str) -> Vec<Result<String, String>> {
    let file = import::prepare_entries(folder, Path::new(name), &[]);
    file.entries.into_iter().map(|e| e.result.map(|p| p.body).map_err(|e| e.to_string())).collect()
}

/// The words of the notes without frontmatter, markup and link targets, counted.
fn words(notes: &[Result<String, String>]) -> std::collections::HashMap<String, usize> {
    let target = regex::Regex::new(r"\[\[[^|\]]*\|").unwrap();
    let mut counts = std::collections::HashMap::new();
    for note in notes {
        let body = note.as_ref().unwrap();
        let text = body.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n")).map_or(body.as_str(), |(_, text)| text);
        for word in target.replace_all(text, "").split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
            *counts.entry(word.to_lowercase()).or_default() += 1;
        }
    }
    counts
}

#[test]
fn every_format_holds_all_the_words_of_the_book() {
    let epub = words(&prepared(&Path::new(FIXTURES).join("../epub"), "harbour-epub3.epub"));
    assert!(epub.len() > 100, "the book it was made from is read");
    for name in ["harbour.mobi", "harbour.prc", "harbour-both.mobi", "harbour.azw3", "harbour-palmdoc.pdb"] {
        let book = words(&prepared(Path::new(FIXTURES), name));
        let mut missing: Vec<_> = epub.iter().filter(|(word, count)| book.get(*word).copied().unwrap_or(0) < **count).map(|(word, _)| word.as_str()).collect();
        missing.sort();
        // PalmDoc is plain text: Calibre writes a link as its words, so the web
        // address is gone, and so is one "Tides" that was a link's title.
        let expected: &[&str] = if name.ends_with(".pdb") { &["example", "https", "org", "tides"] } else { &[] };
        assert_eq!(missing, expected, "{name}");
    }
}

#[test]
fn damaged_and_oversized_books_are_skipped_with_a_reason() {
    let scratch = tempfile::tempdir().unwrap();
    let book = std::fs::read(Path::new(FIXTURES).join("harbour.mobi")).unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(scratch.path().join(name), bytes).unwrap();
    let reason = |name: &str| match prepared(scratch.path(), name).as_slice() {
        [Err(reason)] => reason.clone(),
        other => panic!("{name}: {other:?}"),
    };
    let noise: Vec<u8> = (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();

    // Not a Kindle book at all, behind a name that says so: skipped, not counted as a format.
    let no_book = "damaged or not a readable e-book (it does not start as a Kindle book does)";
    for name in ["noise.mobi", "noise.azw", "noise.azw3"] {
        write(name, &noise);
        assert_eq!(reason(name), no_book);
    }
    write("empty.mobi", b"");
    assert_eq!(reason("empty.mobi"), no_book);
    write("short.mobi", &book[..50]);
    assert_eq!(reason("short.mobi"), no_book);
    // `.pdb` and `.prc` are other things too: counted by the extension.
    write("noise.pdb", &noise);
    write("noise.prc", &noise);
    let unsupported = import::prepare_entries(scratch.path(), Path::new("noise.pdb"), &[]);
    assert!(matches!(unsupported.entries[0].result, Err(import::PrepareError::Unsupported)));
    let unsupported = import::prepare_entries(scratch.path(), Path::new("noise.prc"), &[]);
    assert!(matches!(unsupported.entries[0].result, Err(import::PrepareError::Unsupported)));

    // Cut off: in the list of records, in the first record, in the text.
    write("cut-list.mobi", &book[..100]);
    assert_eq!(reason("cut-list.mobi"), "damaged or not a readable e-book (its list of records is cut off)");
    let first = u32::from_be_bytes(book[78..82].try_into().unwrap()) as usize;
    write("cut-header.mobi", &book[..first + 10]);
    assert_eq!(reason("cut-header.mobi"), "damaged or not a readable e-book (its first record is missing or cut off)");
    let text = u32::from_be_bytes(book[86..90].try_into().unwrap()) as usize;
    write("cut-text.mobi", &book[..text + 10]);
    assert_eq!(reason("cut-text.mobi"), "damaged or not a readable e-book (a text record is missing)");
    // Noise after a good header.
    let mut bad = book.clone();
    bad[text..text + 3000].copy_from_slice(&noise[..3000]);
    write("bad-text.mobi", &bad);
    assert!(reason("bad-text.mobi").starts_with("damaged or not a readable e-book ("), "{}", reason("bad-text.mobi"));

    // A header that says 70 MB of text.
    let mut large = book.clone();
    large[first + 4..first + 8].copy_from_slice(&(70u32 << 20).to_be_bytes());
    write("large.mobi", &large);
    assert_eq!(reason("large.mobi"), "its text unpacks to more than 64 MB");

    // A source file over 100 MB is not read: a sparse file with a book's header.
    let sparse = std::fs::File::create(scratch.path().join("huge.mobi")).unwrap();
    std::io::Write::write_all(&mut &sparse, &book[..78]).unwrap();
    sparse.set_len(101 << 20).unwrap();
    assert_eq!(reason("huge.mobi"), "source file too large to read (101 MB; documents up to 100 MB are read)");
    // Debug symbols of that size are not read either, and are no skipped book.
    let symbols = std::fs::File::create(scratch.path().join("huge.pdb")).unwrap();
    std::io::Write::write_all(&mut &symbols, b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0").unwrap();
    symbols.set_len(101 << 20).unwrap();
    let unsupported = import::prepare_entries(scratch.path(), Path::new("huge.pdb"), &[]);
    assert!(matches!(unsupported.entries[0].result, Err(import::PrepareError::Unsupported)));

    // A PalmDoc text of 11 MB is more than a note holds.
    let mut palm = vec![0u8; 78];
    palm[..4].copy_from_slice(b"Long");
    palm[60..68].copy_from_slice(b"TEXtREAd");
    let line = b"A line of text that is repeated many times over.\n";
    let records: Vec<Vec<u8>> = (0..2750).map(|_| line.repeat(4096 / line.len())).collect();
    palm[76..78].copy_from_slice(&(records.len() as u16 + 1).to_be_bytes());
    let mut at = 78 + 8 * (records.len() + 1) + 2;
    let mut header = vec![0u8; 16];
    header[..2].copy_from_slice(&1u16.to_be_bytes());
    header[8..10].copy_from_slice(&(records.len() as u16).to_be_bytes());
    for record in std::iter::once(&header).chain(&records) {
        palm.extend((at as u32).to_be_bytes());
        palm.extend([0; 4]);
        at += record.len();
    }
    palm.extend([0; 2]);
    std::iter::once(&header).chain(&records).for_each(|r| palm.extend(r));
    write("long.pdb", &palm);
    assert!(reason("long.pdb").starts_with("too large to import as text (1"), "{}", reason("long.pdb"));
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
