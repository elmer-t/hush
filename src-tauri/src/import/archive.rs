//! Archives: a `.zip` is imported as a folder named after it, in its place, and a
//! `.gz` as the one file it holds. The entries go through the same importer as files
//! on disk. Nothing is unpacked to disk: an entry is read into memory, converted and
//! dropped, and every read is capped.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use super::document::Failure;
use super::documents::MAX_SOURCE_BYTES;
use super::rules::CompiledRule;
use super::zipfile::{self, Archive};
use super::{
    Entry, MAX_TEXT_BYTES, PrepareError, Route, Tree, book, docx, epub, file_name, formats, mobi, odt, origin, prepare_from,
    raw_text_entry, scan_tree,
};

/// Entries (files and folders) an archive on disk may hold, archives inside it included.
pub const MAX_ENTRIES: usize = 10_000;
/// Bytes an archive on disk may unpack to, archives inside it included. Entries that
/// are never read (pictures, video) do not count.
pub const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
/// How many times their packed size the entries that are read may unpack to …
const MAX_RATIO: u64 = 200;
/// … once they unpack to more than this: small files of one repeated line pack very well.
const RATIO_FLOOR_BYTES: u64 = 16 * 1024 * 1024;
/// An archive in an archive is read; an archive in that one is not.
const MAX_DEPTH: usize = 2;
/// Folders deep an entry may be. The walk over the folders recurses per level, and a
/// zip name of 64 kB can hold 32,000 of them.
const MAX_FOLDER_DEPTH: usize = 64;
/// Bytes the path of an entry may have.
const MAX_NAME_BYTES: usize = 1024;

/// Where an archive is read from, what is left of its allowance, and what was counted.
pub struct Context<'a> {
    pub rules: &'a [CompiledRule],
    /// The archive's modified time, for entries that carry none.
    pub modified: i64,
    /// 1 for an archive on disk.
    pub depth: usize,
    /// Bytes that may still be unpacked.
    pub budget: u64,
    /// Entries that may still be listed.
    pub entries: usize,
    /// System and code files left out, as [`super::Scan::ignored`].
    pub ignored: usize,
    /// Files of saved web pages left out, as [`super::Scan::page_assets`].
    pub page_assets: usize,
    /// The names of the archives being read, outermost first: where a note read now
    /// came from, before its own file name.
    pub archives: Vec<String>,
}

impl<'a> Context<'a> {
    pub fn new(rules: &'a [CompiledRule], modified: i64) -> Self {
        Self { rules, modified, depth: 1, budget: MAX_UNPACKED_BYTES, entries: MAX_ENTRIES, ignored: 0, page_assets: 0, archives: Vec::new() }
    }
}

fn skip(rel: &Path, reason: impl Into<String>) -> Entry {
    Entry { rel: rel.to_path_buf(), result: Err(PrepareError::Unreadable(reason.into())) }
}

/// Whether the file at `rel` is read as several files: an archive, or a book.
pub fn is_archive(rel: &Path) -> bool {
    let kind = formats::extension(rel);
    matches!(kind.as_str(), "zip" | "gz" | "epub") || mobi::has_extension(rel)
}

/// The notes of a Kindle or Palm book at `rel` of `len` bytes: a folder of chapters,
/// or one entry when it is no book or cannot be read. `bytes` is the whole file, or
/// for a file that is no book (by [`mobi::kind`]) may be only its start. `archives`
/// are the archives the book is in, as for [`prepare_from`].
pub fn expand_palm(
    rel: &Path,
    archives: &[String],
    bytes: &[u8],
    len: u64,
    modified: i64,
    rules: &[CompiledRule],
    unpacked: &mut u64,
) -> Vec<Entry> {
    let one = |result| vec![Entry { rel: rel.to_path_buf(), result }];
    let failed = |failure| {
        let whole = (bytes.len() as u64 == len).then(|| bytes.to_vec());
        vec![raw_text_entry(rel, archives, whole, modified, rules, failure)]
    };
    match mobi::kind(bytes) {
        // `.pdb` and `.prc` are names of other things too (debug symbols, Palm
        // programs): counted by the extension, like any file that is not read.
        mobi::Kind::Other if matches!(formats::extension(rel).as_str(), "pdb" | "prc") => one(Err(PrepareError::Unsupported)),
        // The other names say Kindle book: this one is damaged, or text with a wrong name.
        mobi::Kind::Other => {
            failed(Failure::Damaged("damaged or not a readable e-book (it does not start as a Kindle book does)".into()))
        }
        mobi::Kind::Unread(format) => one(Err(PrepareError::UnsupportedDocument(format.into()))),
        mobi::Kind::Mobi | mobi::Kind::PalmDoc => match mobi::read_counted(bytes, unpacked) {
            Ok((route, book)) => {
                book::entries(rel, &formats::extension(rel), route, &origin(archives, rel), book, modified, rules)
            }
            Err(failure) => failed(failure),
        },
    }
}

/// The notes of a zip at `rel`: one entry per file in it, under a folder named after
/// the archive, or one entry for the archive when it is refused or holds nothing to
/// import. A zip that is a Word or OpenDocument file is that document.
pub fn expand_zip<R: Read + Seek>(rel: &Path, mut reader: R, len: u64, context: &mut Context) -> Vec<Entry> {
    let counted = (context.ignored, context.page_assets);
    let outer = context.archives.len();
    let read = read_zip(rel, &mut reader, len, context);
    context.archives.truncate(outer);
    match read {
        Ok(entries) => entries,
        Err(failure) => {
            // Refused whole: what was counted inside it does not count either.
            (context.ignored, context.page_assets) = counted;
            vec![failed_archive(rel, &mut reader, len, context, failure)]
        }
    }
}

/// The entry of an archive at `rel` of `len` bytes, read from `reader`, that its
/// reader turned down with `failure`: the archive as raw text when it could not be
/// parsed and is text, else the reader's reason.
fn failed_archive<R: Read + Seek>(rel: &Path, reader: &mut R, len: u64, context: &Context, failure: Failure) -> Entry {
    let whole = || {
        let mut bytes = Vec::with_capacity(len as usize);
        reader.seek(SeekFrom::Start(0)).ok()?;
        reader.take(MAX_TEXT_BYTES + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 == len).then_some(bytes)
    };
    let bytes = (matches!(failure, Failure::Damaged(_)) && len <= MAX_TEXT_BYTES).then(whole).flatten();
    raw_text_entry(rel, &context.archives, bytes, context.modified, context.rules, failure)
}

/// [`expand_zip`], or why the archive is refused whole.
fn read_zip<R: Read + Seek>(rel: &Path, reader: R, len: u64, context: &mut Context) -> Result<Vec<Entry>, Failure> {
    let mut zip = Archive::open(reader)?;
    if epub::is_epub(&zip) {
        // A book, also behind a `.zip` name: a folder of its chapters.
        let book = epub::read(&mut zip, &mut context.budget)?;
        let origin = origin(&context.archives, rel);
        return Ok(book::entries(rel, "epub", Route::Epub, &origin, book, context.modified, context.rules));
    }
    if formats::extension(rel) == "epub" {
        return Err(Failure::Damaged("damaged or not an EPUB book (no container file)".into()));
    }
    if docx::is_docx(&mut zip) || odt::is_odt(&mut zip) {
        let mut reader = zip.into_inner();
        let result = match reader.seek(SeekFrom::Start(0)) {
            Ok(_) => prepare_from(rel, &context.archives, &mut reader, len, context.modified, context.rules),
            Err(e) => Err(e.into()),
        };
        return Ok(vec![Entry { rel: rel.to_path_buf(), result }]);
    }
    if zip.len() > MAX_ENTRIES {
        return Err(Failure::Refused(format!("{} entries in the archive; up to {MAX_ENTRIES} are read", zip.len())));
    }
    if zip.len() > context.entries {
        return Err(Failure::Refused(format!(
            "more than {MAX_ENTRIES} entries in the archive it is in; up to {MAX_ENTRIES} are read"
        )));
    }
    context.entries -= zip.len();
    let listed: Vec<Option<zipfile::Entry>> = (0..zip.len()).map(|i| zip.entry(i)).collect();
    let nameless = listed.iter().filter(|e| e.is_none()).count();
    let entries: Vec<zipfile::Entry> = listed.into_iter().flatten().filter(|e| !e.is_dir).collect();
    if entries.iter().any(|e| e.encrypted) {
        return Err(Failure::Refused("password-protected".into()));
    }
    let shown = |name: &str| name.chars().take(60).collect::<String>();
    if let Some(entry) = entries.iter().find(|e| !zipfile::is_safe_name(&e.name)) {
        return Err(Failure::Refused(format!("an entry with an unsafe path ('{}')", shown(&entry.name))));
    }
    let too_deep = |e: &&zipfile::Entry| e.name.len() > MAX_NAME_BYTES || e.name.split('/').count() > MAX_FOLDER_DEPTH;
    if let Some(entry) = entries.iter().find(too_deep) {
        return Err(Failure::Refused(format!(
            "an entry with a path longer than {MAX_NAME_BYTES} bytes or deeper than {MAX_FOLDER_DEPTH} folders ('{}…')",
            shown(&entry.name)
        )));
    }

    let tree = ZipTree::new(&entries);
    let scan = scan_tree(&tree)
        .map_err(|_| Failure::Damaged("damaged or not a zip file (its folders could not be listed)".into()))?;
    let folder = rel.with_extension("");
    // Pictures and the like are counted by their name and never unpacked.
    let read = |file: &Path| is_archive(file) || !formats::never_text(file);
    let sizes = |size: fn(&zipfile::Entry) -> u64| {
        scan.files.iter().filter(|f| read(f)).filter_map(|f| tree.entry(f)).map(size).fold(0, u64::saturating_add)
    };
    let (unpacked, packed) = (sizes(|e| e.size), sizes(|e| e.compressed_size).max(1));
    if unpacked > MAX_UNPACKED_BYTES {
        return Err(Failure::Refused(too_large()));
    }
    if unpacked > RATIO_FLOOR_BYTES && unpacked / packed > MAX_RATIO {
        return Err(Failure::Refused(format!("unpacks to {} times its size; up to {MAX_RATIO} times is read", unpacked / packed)));
    }

    // Popped by [`expand_zip`], also when the archive is refused halfway.
    context.archives.push(file_name(rel));
    let mut out = Vec::new();
    for file in &scan.files {
        let inner = folder.join(file);
        let Some(entry) = tree.entry(file) else { continue };
        if !read(file) {
            out.push(Entry { rel: inner, result: Err(PrepareError::Unsupported) });
            continue;
        }
        let limit = MAX_SOURCE_BYTES.min(context.budget);
        let bytes = match zip.read_index(entry.index, limit) {
            Ok(bytes) => bytes,
            // Archives inside this one used up what it may unpack to.
            Err(zipfile::Error::TooLarge { .. }) if context.budget < MAX_SOURCE_BYTES => return Err(Failure::Refused(too_large())),
            Err(e) => {
                // A read that fails halfway has still been unpacked that far.
                context.budget -= entry.size.min(limit);
                out.push(skip(&inner, e.to_string()));
                continue;
            }
        };
        context.budget -= bytes.len() as u64;
        let modified = entry.modified.unwrap_or(context.modified);
        out.extend(expand_bytes(&inner, bytes, modified, context));
    }
    if !out.iter().any(|e| e.result.is_ok()) {
        // No folder for an archive of pictures. The first reason a file gave, if any.
        let reason = out.iter().find_map(|e| match &e.result {
            Err(PrepareError::Unreadable(reason)) => Some(format!(" ({reason})")),
            _ => None,
        });
        return Err(Failure::Refused(format!("nothing to import among its {} files{}", entries.len(), reason.unwrap_or_default())));
    }
    out.extend(tree.shadowed.iter().map(|e| skip(&folder.join(&e.name), "another entry in the archive has the same name")));
    if nameless > 0 {
        out.push(skip(rel, format!("{nameless} entries with a name that cannot be read were left out")));
    }
    context.ignored += scan.ignored;
    context.page_assets += scan.page_assets;
    Ok(out)
}

/// The note of a `.gz` at `rel`: the one file it holds, named as the archive without
/// its `.gz`.
pub fn expand_gz<R: Read + Seek>(rel: &Path, mut reader: R, len: u64, context: &mut Context) -> Vec<Entry> {
    let inner = rel.with_extension("");
    if !is_archive(&inner) && formats::never_text(&inner) {
        // A `.tar.gz` is counted as `.tar` without being unpacked.
        return vec![Entry { rel: inner, result: Err(PrepareError::Unsupported) }];
    }
    let limit = MAX_SOURCE_BYTES.min(context.budget);
    let mut bytes = Vec::new();
    // Multi: a gzip file may be several streams one after the other (`cat a.gz b.gz`).
    if let Err(e) = flate2::read::MultiGzDecoder::new(&mut reader).take(limit + 1).read_to_end(&mut bytes) {
        context.budget -= (bytes.len() as u64).min(limit);
        let failure = Failure::Damaged(format!("damaged or not a gzip file ({e})"));
        return vec![failed_archive(rel, &mut reader, len, context, failure)];
    }
    if bytes.len() as u64 > limit {
        context.budget -= limit;
        let reason = if limit == MAX_SOURCE_BYTES { format!("unpacks to more than {} MB", limit >> 20) } else { too_large() };
        return vec![skip(rel, reason)];
    }
    context.budget -= bytes.len() as u64;
    let modified = context.modified;
    context.archives.push(file_name(rel));
    let entries = expand_bytes(&inner, bytes, modified, context);
    context.archives.pop();
    entries
}

/// One file out of an archive, last changed at `modified`: an archive itself, or a
/// file like any on disk.
fn expand_bytes(rel: &Path, bytes: Vec<u8>, modified: i64, context: &mut Context) -> Vec<Entry> {
    let len = bytes.len() as u64;
    if !is_archive(rel) {
        let result = prepare_from(rel, &context.archives, &mut Cursor::new(bytes), len, modified, context.rules);
        return vec![Entry { rel: rel.to_path_buf(), result }];
    }
    let kind = formats::extension(rel);
    if mobi::has_extension(rel) {
        if context.budget == 0 {
            return vec![skip(rel, too_large())];
        }
        // The text of the book counts towards what the archive may unpack to, also
        // when the book is refused after unpacking.
        let mut unpacked = 0;
        let entries = expand_palm(rel, &context.archives, &bytes, len, modified, context.rules, &mut unpacked);
        context.budget = context.budget.saturating_sub(unpacked);
        return entries;
    }
    // A book is no level: nothing in it is unpacked as an archive. A `.gz` is one: a
    // `.gz` that unpacks to itself would otherwise never end.
    let level = usize::from(kind != "epub");
    if context.depth + level > MAX_DEPTH {
        return vec![skip(rel, "an archive inside an archive inside an archive; two levels are read")];
    }
    let outer = std::mem::replace(&mut context.modified, modified);
    context.depth += level;
    let entries = match kind.as_str() {
        "gz" => expand_gz(rel, Cursor::new(bytes), len, context),
        _ => expand_zip(rel, Cursor::new(bytes), len, context),
    };
    context.depth -= level;
    context.modified = outer;
    entries
}

fn too_large() -> String {
    format!("unpacks to more than {} MB", MAX_UNPACKED_BYTES >> 20)
}

/// The files of a zip as a folder tree, for the same walk as a folder on disk.
struct ZipTree<'a> {
    top: Folder<'a>,
    /// Files with the name of a folder or of an earlier file: those win.
    shadowed: Vec<&'a zipfile::Entry>,
}

#[derive(Default)]
struct Folder<'a> {
    folders: BTreeMap<&'a str, Folder<'a>>,
    files: BTreeMap<&'a str, &'a zipfile::Entry>,
}

impl<'a> ZipTree<'a> {
    fn new(entries: &'a [zipfile::Entry]) -> Self {
        let mut top = Folder::default();
        let mut shadowed = Vec::new();
        for entry in entries {
            let steps: Vec<&str> = entry.name.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
            let Some((file, dirs)) = steps.split_last() else { continue };
            let mut folder = &mut top;
            for dir in dirs {
                shadowed.extend(folder.files.remove(dir));
                folder = folder.folders.entry(dir).or_default();
            }
            if folder.folders.contains_key(file) || folder.files.contains_key(file) {
                shadowed.push(entry);
            } else {
                folder.files.insert(file, entry);
            }
        }
        Self { top, shadowed }
    }

    fn folder(&self, dir: &Path) -> Option<&Folder<'a>> {
        dir.components().try_fold(&self.top, |folder, step| folder.folders.get(step.as_os_str().to_str()?))
    }

    fn entry(&self, file: &Path) -> Option<&'a zipfile::Entry> {
        let folder = self.folder(file.parent().unwrap_or(Path::new("")))?;
        folder.files.get(file.file_name()?.to_str()?).copied()
    }
}

impl Tree for ZipTree<'_> {
    fn list(&self, dir: &Path) -> std::io::Result<Vec<(OsString, bool)>> {
        let Some(folder) = self.folder(dir) else { return Ok(Vec::new()) };
        let mut names: Vec<(OsString, bool)> = folder.folders.keys().map(|name| (OsString::from(name), true)).collect();
        names.extend(folder.files.keys().map(|name| (OsString::from(name), false)));
        names.sort();
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::zipfile::tests::zip_of;

    fn zip(rel: &str, bytes: &[u8]) -> Vec<Entry> {
        expand_zip(Path::new(rel), Cursor::new(bytes), bytes.len() as u64, &mut Context::new(&[], 1_000_000_000_000))
    }

    /// `path: title` for a note, `path: !reason` for anything else.
    fn listed(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| {
                let path = e.rel.to_string_lossy().replace('\\', "/");
                match &e.result {
                    Ok(p) => format!("{path}: {} in {}", p.title, p.folder),
                    Err(e) => format!("{path}: !{e}"),
                }
            })
            .collect()
    }

    #[test]
    fn a_zip_is_a_folder_of_its_files() {
        let bytes = zip_of(&[
            ("readme.txt", b"Read me first."),
            ("letters/", b""),
            ("letters/jan.md", b"# Jan\n\nDear Jan."),
            ("letters/deep/down/piet.txt", b"Dear Piet."),
            ("page.html", b"<html><body><h1>Page</h1><p>Saved.</p></body></html>"),
            ("page_files/style.css", b"p { }"),
            ("page_files/logo.png", b"\x89PNG"),
            ("photo.jpg", b"\xFF\xD8\xFF"),
            ("setup.ini", b"[a]"),
            (".hidden/secret.txt", b"not this"),
            ("__MACOSX/._readme.txt", b"\0\x05\x16\x07"),
        ]);
        // Hidden files and folders are left out, as on disk.
        let mut context = Context::new(&[], 0);
        let entries = expand_zip(Path::new("old/archive.zip"), Cursor::new(&bytes), bytes.len() as u64, &mut context);
        assert_eq!((context.ignored, context.page_assets), (1, 2), "setup.ini and the two files of the page");
        assert_eq!(
            listed(&entries),
            [
                "old/archive/letters/deep/down/piet.txt: piet in old/archive/letters/deep/down",
                "old/archive/letters/jan.md: jan in old/archive/letters",
                "old/archive/page.html: page in old/archive",
                "old/archive/photo.jpg: !format not supported yet",
                "old/archive/readme.txt: readme in old/archive",
            ]
        );
    }

    #[test]
    fn archives_in_archives_are_read_two_levels_deep() {
        let third = zip_of(&[("c.txt", b"third level")]);
        let second = zip_of(&[("b.txt", b"second level"), ("third.zip", &third)]);
        let first = zip_of(&[("a.txt", b"first level"), ("second.zip", &second)]);
        assert_eq!(
            listed(&zip("first.zip", &first)),
            [
                "first/a.txt: a in first",
                "first/second/b.txt: b in first/second",
                "first/second/third.zip: !an archive inside an archive inside an archive; two levels are read",
            ]
        );
    }

    #[test]
    fn a_zip_that_is_a_document_is_that_document() {
        let docx = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/office/ferry-libreoffice.docx")).unwrap();
        let entries = zip("renamed.zip", &docx);
        assert_eq!(listed(&entries), ["renamed.zip: renamed in "]);
        assert!(entries[0].result.as_ref().unwrap().body.contains("Vlieland"));
        let odt = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/office/ferry-libreoffice.odt")).unwrap();
        let entries = zip("old/renamed.zip", &odt);
        assert_eq!(listed(&entries), ["old/renamed.zip: renamed in old"]);
        assert!(entries[0].result.as_ref().unwrap().body.contains("Vlieland"));
        // And inside an archive, under their own names.
        let outer = zip_of(&[("docs/ferry.docx", &docx), ("docs/ferry.odt", &odt)]);
        assert_eq!(
            listed(&zip("outer.zip", &outer)),
            ["outer/docs/ferry.docx: ferry in outer/docs", "outer/docs/ferry.odt: ferry in outer/docs"]
        );
    }

    #[test]
    fn a_book_is_a_folder_of_its_chapters_wherever_it_is() {
        let epub = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/epub/lighthouse-handmade.epub")).unwrap();
        let chapters = |folder: &str| {
            [
                format!("{folder}lighthouse/01 The Tower.epub: 01 The Tower in {folder}lighthouse"),
                format!("{folder}lighthouse/02 The Keepers of the Light.epub: 02 The Keepers of the Light in {folder}lighthouse"),
            ]
        };
        assert_eq!(listed(&zip("books/lighthouse.epub", &epub)), chapters("books/"));
        // Behind a `.zip` name it is still a book, not a folder of XHTML files.
        assert_eq!(listed(&zip("books/lighthouse.zip", &epub)), chapters("books/"));
        // In an archive in an archive: a book is no third level.
        let inner = zip_of(&[("lighthouse.epub", &epub)]);
        let outer = zip_of(&[("inner.zip", &inner), ("note.txt", b"A note.")]);
        let lines = listed(&zip("outer.zip", &outer));
        assert_eq!(lines[..2], chapters("outer/inner/"));
        assert_eq!(lines[2..], ["outer/note.txt: note in outer"]);
        // An `.epub` that is some other zip is not unpacked as an archive.
        let other = zip_of(&[("a.txt", b"alpha")]);
        assert_eq!(listed(&zip("a.epub", &other)), ["a.epub: !damaged or not an EPUB book (no container file)"]);
        assert!(listed(&zip("a.epub", b"MOBI\0, not a zip"))[0].starts_with("a.epub: !damaged or not a zip file"));
        assert_eq!(listed(&zip("a.epub", b"Text, not a zip")), ["a.epub: a in "], "imported as raw text");
    }

    #[test]
    fn a_kindle_book_in_an_archive_is_a_folder_of_its_chapters() {
        let fixture = |name: &str| std::fs::read(format!("{}/tests/fixtures/import/kindle/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mobi = fixture("harbour.mobi");
        let lines = listed(&zip("books.zip", &zip_of(&[("shelf/harbour.mobi", &mobi), ("note.txt", b"A note.")])));
        assert!(lines.len() > 2, "{lines:?}");
        let (rest, chapters): (Vec<_>, Vec<_>) = lines.iter().partition(|line| line.contains("note.txt"));
        for line in chapters {
            assert!(line.starts_with("books/shelf/harbour/") && line.ends_with(" in books/shelf/harbour"), "{line}");
            assert!(line.contains(".mobi: "), "{line}");
        }
        assert_eq!(rest, ["books/note.txt: note in books"]);
        // Formats that are not read, and files that only share the extension, are no notes.
        let lines = listed(&zip(
            "old.zip",
            &zip_of(&[("a.pdb", &fixture("harbour-ereader.pdb")), ("b.pdb", &fixture("symbols.pdb")), ("c.mobi", &fixture("protected.mobi")), ("note.txt", b"A note.")]),
        ));
        assert_eq!(
            lines,
            ["old/a.pdb: !eReader book, not supported yet", "old/b.pdb: !format not supported yet", "old/c.mobi: !protected (DRM)", "old/note.txt: note in old"]
        );
        // A cut-off book is reported, and the rest of the archive is read.
        let lines = listed(&zip("cut.zip", &zip_of(&[("harbour.mobi", &mobi[..mobi.len() / 3]), ("note.txt", b"A note.")])));
        assert_eq!(lines, ["cut/harbour.mobi: !damaged or not a readable e-book (its first record is missing or cut off)", "cut/note.txt: note in cut"]);
        // A book that is refused after unpacking has still used the allowance.
        let mut noise = mobi[..78].to_vec();
        noise[76..78].copy_from_slice(&2u16.to_be_bytes());
        noise.extend([0, 0, 0, 96, 0, 0, 0, 0, 0, 0, 0, 112, 0, 0, 0, 0, 0, 0]);
        let mut header = [0u8; 16];
        header[1] = 1;
        header[9] = 1;
        noise.extend(header);
        noise.extend((0..4000u32).map(|i| (i * 7 % 256) as u8));
        let mut context = Context::new(&[], 0);
        let before = context.budget;
        let lines = listed(&expand_bytes(Path::new("noise.mobi"), noise, 0, &mut context));
        assert_eq!(lines, ["noise.mobi: !damaged or not a readable e-book (its text does not unpack to text)"]);
        assert_eq!(before - context.budget, 4000);
    }

    #[test]
    fn archives_that_cannot_be_trusted_are_refused_whole() {
        let reason = |bytes: &[u8]| listed(&zip("a.zip", bytes)).join("; ");
        // A zip bomb: 40 MB of one letter in 40 kB.
        let bomb = zip_of(&[("big.txt", &vec![b'a'; 40 << 20])]);
        assert!(bomb.len() < 100_000);
        assert!(reason(&bomb).starts_with("a.zip: !unpacks to "), "{}", reason(&bomb));
        assert!(reason(&bomb).ends_with(" times its size; up to 200 times is read"), "{}", reason(&bomb));
        // Paths that leave the archive.
        for name in ["../../evil.txt", "/etc/passwd.txt", "C:/Windows/evil.txt", "a/../../evil.txt"] {
            let bytes = zip_of(&[("ok.txt", b"fine"), (name, b"evil")]);
            assert_eq!(reason(&bytes), format!("a.zip: !an entry with an unsafe path ('{name}')"));
        }
        // Paths made to exhaust the walk over the folders: 32,000 levels fit in one name.
        let deep = "a/".repeat(32_000) + "x.txt";
        let long = "a".repeat(2_000) + ".txt";
        let levels = "a/".repeat(MAX_FOLDER_DEPTH) + "x.txt";
        for name in [&deep, &long, &levels] {
            let refused = reason(&zip_of(&[("ok.txt", b"fine"), (name, b"evil")]));
            assert!(refused.starts_with("a.zip: !an entry with a path longer than 1024 bytes or deeper than 64 folders"), "{refused}");
        }
        assert_eq!(reason(&zip_of(&[("a.png", b"\x89PNG"), ("b.exe", b"MZ")])), "a.zip: !nothing to import among its 2 files");
        assert_eq!(reason(&zip_of(&[])), "a.zip: !nothing to import among its 0 files");
        assert!(reason(b"PK\x03\x04 and nothing else").starts_with("a.zip: !damaged or not a zip file"));
        let many: Vec<(String, &[u8])> = (0..=MAX_ENTRIES).map(|i| (format!("{i}.txt"), &b"x"[..])).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        assert_eq!(reason(&zip_of(&many)), "a.zip: !10001 entries in the archive; up to 10000 are read");
    }

    #[test]
    fn names_from_other_systems_are_read() {
        let deepest = "a/".repeat(MAX_FOLDER_DEPTH - 1) + "x.txt";
        let bytes = zip_of(&[("Re: offer.txt", b"An offer."), ("log\\12:30 notes.md", b"Notes."), (&deepest, b"Deep.")]);
        let lines = listed(&zip("a.zip", &bytes));
        assert_eq!(lines[0], "a/Re: offer.txt: Re: offer in a");
        assert!(lines[1].contains("/x.txt: x in a/a/"), "{lines:?}");
        assert_eq!(lines[2], "a/log/12:30 notes.md: 12:30 notes in a/log");
    }

    #[test]
    fn a_file_with_the_name_of_a_folder_is_reported() {
        let bytes = zip_of(&[("a", b"A file."), ("a/b.txt", b"In the folder."), ("c.txt", b"C.")]);
        assert_eq!(
            listed(&zip("x.zip", &bytes)),
            ["x/a/b.txt: b in x/a", "x/c.txt: c in x", "x/a: !another entry in the archive has the same name"]
        );
    }

    /// `bytes` with every little-endian `from` replaced by `to`: a zip that states
    /// another size than it holds.
    fn restated(mut bytes: Vec<u8>, from: u32, to: u32) -> Vec<u8> {
        let mut patched = 0;
        for i in 0..bytes.len() - 4 {
            if bytes[i..i + 4] == from.to_le_bytes() {
                bytes[i..i + 4].copy_from_slice(&to.to_le_bytes());
                patched += 1;
            }
        }
        assert!(patched >= 2, "local header and directory");
        bytes
    }

    #[test]
    fn stated_sizes_are_checked_and_not_trusted() {
        let big = vec![b'a'; 200_000];
        // Stated as 300 MB: refused before anything is unpacked.
        let stated_large = restated(zip_of(&[("big.txt", &big), ("ok.txt", b"fine")]), 200_000, 300 << 20);
        assert_eq!(listed(&zip("a.zip", &stated_large)), ["a.zip: !unpacks to more than 256 MB"]);
        // The same size on a picture does not count: pictures are never unpacked.
        let picture = restated(zip_of(&[("big.jpg", &big), ("ok.txt", b"fine")]), 200_000, 300 << 20);
        assert_eq!(listed(&zip("a.zip", &picture)), ["a/big.jpg: !format not supported yet", "a/ok.txt: ok in a"]);
        // Stated as 10 bytes: that file fails, the rest is read, and the 10 bytes count.
        let stated_small = restated(zip_of(&[("big.txt", &big), ("ok.txt", b"fine")]), 200_000, 10);
        let mut context = Context::new(&[], 0);
        let entries = expand_zip(Path::new("a.zip"), Cursor::new(&stated_small), stated_small.len() as u64, &mut context);
        let lines = listed(&entries);
        assert!(lines[0].starts_with("a/big.txt: !damaged or not a zip file"), "{lines:?}");
        assert_eq!(lines[1..], ["a/ok.txt: ok in a"]);
        assert_eq!(context.budget, MAX_UNPACKED_BYTES - 10 - 4);
    }

    #[test]
    fn the_entry_limit_is_shared_with_the_archives_inside() {
        let many: Vec<(String, &[u8])> = (0..6_000).map(|i| (format!("{i}.txt"), &b"x"[..])).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        let inner = zip_of(&many);
        let outer = zip_of(&[("one.zip", &inner), ("two.zip", &inner)]);
        let entries = zip("a.zip", &outer);
        assert_eq!(entries.len(), 6_001);
        assert_eq!(
            listed(&entries[6_000..]),
            ["a/two.zip: !more than 10000 entries in the archive it is in; up to 10000 are read"]
        );
    }

    #[test]
    fn entries_get_dates_topics_and_rules_like_files() {
        use crate::import::rules::{Rule, Source, Target};
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        let rule = Rule {
            name: "r".into(),
            enabled: true,
            source: Source::FileName,
            lines: 1,
            pattern: "^(jr)".into(),
            target: Target::Tag,
            map: vec![("jr".into(), "journal".into())],
            strip: true,
        };
        let rules = [rule.compile().unwrap()];
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let dated = SimpleFileOptions::default().last_modified_time(zip::DateTime::from_date_and_time(2019, 3, 4, 5, 6, 8).unwrap());
        writer.start_file("jr harbour.txt", dated).unwrap();
        writer.write_all(b"A day at the harbour.").unwrap();
        // 1980-01-01 is the date of an entry without one.
        writer.start_file("undated.txt", SimpleFileOptions::default().last_modified_time(zip::DateTime::default())).unwrap();
        writer.write_all(b"No date.").unwrap();
        let bytes = writer.finish().unwrap().into_inner();

        let archive_time = 1_700_000_000_000;
        let mut context = Context::new(&rules, archive_time);
        let entries = expand_zip(Path::new("old/diary.zip"), Cursor::new(&bytes), bytes.len() as u64, &mut context);
        let note = |i: usize| entries[i].result.as_ref().unwrap();
        assert_eq!((note(0).title.as_str(), note(0).folder.as_str()), ("harbour", "old/diary"));
        assert!(note(0).body.contains("journal"), "the rule's tag: {}", note(0).body);
        assert!(note(0).body.contains("topic: old"), "the top folder of the source: {}", note(0).body);
        assert_eq!(note(0).created_at, chrono::DateTime::parse_from_rfc3339("2019-03-04T05:06:08Z").unwrap().timestamp_millis());
        assert_eq!(note(1).created_at, archive_time, "the archive's time for an entry without one");
        // An archive in the source folder itself: its name is the top folder.
        let entries = expand_zip(Path::new("diary.zip"), Cursor::new(&bytes), bytes.len() as u64, &mut Context::new(&rules, 0));
        assert!(entries[0].result.as_ref().unwrap().body.contains("topic: diary"));
    }

    #[test]
    fn the_allowance_is_for_the_whole_archive() {
        let bytes = zip_of(&[("a.txt", &[b'a'; 600]), ("b.txt", &[b'b'; 600])]);
        let mut context = Context::new(&[], 0);
        context.budget = 1000;
        let entries = expand_zip(Path::new("a.zip"), Cursor::new(&bytes), bytes.len() as u64, &mut context);
        assert_eq!(listed(&entries), ["a.zip: !unpacks to more than 256 MB"]);
    }

    fn gz(content: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(content).unwrap();
        encoder.finish().unwrap()
    }

    fn expand(rel: &str, bytes: &[u8]) -> Vec<String> {
        listed(&expand_gz(Path::new(rel), Cursor::new(bytes), bytes.len() as u64, &mut Context::new(&[], 0)))
    }

    #[test]
    fn a_gz_is_the_file_inside_it() {
        assert_eq!(expand("logs/notes.txt.gz", &gz(b"Some notes.")), ["logs/notes.txt: notes in logs"]);
        assert_eq!(expand("inner.zip.gz", &gz(&zip_of(&[("a.txt", b"alpha")]))), ["inner/a.txt: a in inner"]);
        // Counted by its name, without unpacking it: these bytes are no gzip.
        assert_eq!(expand("backup.tar.gz", b"not looked at"), ["backup.tar: !format not supported yet"]);
        // Two streams one after the other are one file (`cat a.gz b.gz`).
        let two = [gz(b"First part.\n"), gz(b"Second part.")].concat();
        let entries = expand_gz(Path::new("two.txt.gz"), Cursor::new(&two), two.len() as u64, &mut Context::new(&[], 0));
        assert!(entries[0].result.as_ref().unwrap().body.contains("Second part."));
        assert!(expand("not.gz", b"\x1f\x8b\x08\0 binary")[0].starts_with("not.gz: !damaged or not a gzip file"));
    }

    #[test]
    fn a_gz_is_capped() {
        // 100 MB and one byte of zeros in about 100 kB.
        let big = gz(&vec![0; MAX_SOURCE_BYTES as usize + 1]);
        assert!(big.len() < 1 << 20);
        assert_eq!(expand("big.txt.gz", &big), ["big.txt.gz: !unpacks to more than 100 MB"]);
        // Inside an archive that has less left, the archive's limit is the one named.
        let mut context = Context::new(&[], 0);
        context.budget = 1000;
        let small = gz(&[b'a'; 2000]);
        let entries = expand_gz(Path::new("a.txt.gz"), Cursor::new(&small), small.len() as u64, &mut context);
        assert_eq!(listed(&entries), ["a.txt.gz: !unpacks to more than 256 MB"]);
        assert_eq!(context.budget, 0);
    }

    #[test]
    fn damaged_gz_files_are_survived() {
        let bytes = gz(b"Some notes, long enough to cut. Some notes, long enough to cut again.");
        for end in 0..bytes.len() {
            let cut = expand("cut.txt.gz", &bytes[..end]);
            assert!(cut[0].starts_with("cut.txt.gz: !damaged or not a gzip file"), "{end}: {cut:?}");
        }
        for at in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            let _ = expand("bad.txt.gz", &bad);
        }
    }

    #[test]
    fn damaged_archives_are_survived() {
        let inner = zip_of(&[("c.txt", b"gamma gamma gamma")]);
        let bytes = zip_of(&[("a.txt", b"alpha alpha alpha alpha"), ("dir/b.md", b"# beta"), ("in.zip", &inner)]);
        for end in 0..bytes.len() {
            let _ = zip("cut.zip", &bytes[..end]);
        }
        for at in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            let _ = zip("bad.zip", &bad);
        }
    }

    const TEXT: &[u8] = b"Shopping list\n\nmilk, bread\n";

    /// The note's route and warnings, or why there is none.
    fn raw(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match &e.result {
                Ok(p) => {
                    let route = p.body.lines().find(|l| l.starts_with(super::super::IMPORTED_AS_KEY)).unwrap_or_default();
                    format!("{route} | {}", p.warnings.join(" | "))
                }
                Err(e) => format!("!{e}"),
            })
            .collect()
    }

    #[test]
    fn a_text_file_with_an_archive_name_imports_as_raw_text() {
        let entries = zip("old/notes.zip", TEXT);
        assert_eq!(listed(&entries), ["old/notes.zip: notes in old"]);
        let note = raw(&entries).remove(0);
        assert!(note.starts_with("imported_as: raw-text | imported as raw text: reading the .zip file failed: damaged or not a zip file ("), "{note}");
        assert!(entries[0].result.as_ref().unwrap().body.contains("milk, bread"));

        let book = zip("notes.epub", TEXT);
        assert_eq!(listed(&book), ["notes.epub: notes in "]);
        assert!(raw(&book)[0].contains("reading the .epub file failed: damaged or not a zip file"), "{:?}", raw(&book));

        let gz = expand_gz(Path::new("notes.gz"), Cursor::new(TEXT), TEXT.len() as u64, &mut Context::new(&[], 0));
        assert_eq!(listed(&gz), ["notes.gz: notes in "]);
        assert!(raw(&gz)[0].contains("reading the .gz file failed: damaged or not a gzip file"), "{:?}", raw(&gz));

        for name in ["notes.mobi", "notes.azw3"] {
            let kindle = expand_palm(Path::new(name), &[], TEXT, TEXT.len() as u64, 0, &[], &mut 0);
            assert_eq!(listed(&kindle), [format!("{name}: notes in ")]);
            assert!(raw(&kindle)[0].contains("failed: damaged or not a readable e-book (it does not start as a Kindle book does)"));
        }
        // Only the start of the file at hand: not known to be text.
        let kindle = expand_palm(Path::new("notes.mobi"), &[], TEXT, 1 << 20, 0, &[], &mut 0);
        assert_eq!(raw(&kindle), ["!damaged or not a readable e-book (it does not start as a Kindle book does)"]);
        // Not a book's name: counted, as before.
        let pdb = expand_palm(Path::new("notes.pdb"), &[], TEXT, TEXT.len() as u64, 0, &[], &mut 0);
        assert_eq!(listed(&pdb), ["notes.pdb: !format not supported yet"]);
    }

    #[test]
    fn a_text_file_with_an_archive_name_inside_an_archive_imports_as_raw_text() {
        let outer = zip_of(&[("notes.zip", TEXT), ("notes.gz", TEXT), ("a.txt", b"alpha")]);
        let entries = zip("outer.zip", &outer);
        assert_eq!(listed(&entries), ["outer/a.txt: a in outer", "outer/notes.gz: notes in outer", "outer/notes.zip: notes in outer"]);
        assert!(raw(&entries)[2].contains("raw-text | imported as raw text: reading the .zip file failed"), "{:?}", raw(&entries));
        let origin = &entries[2].result.as_ref().unwrap().body;
        assert!(origin.contains("outer.zip") && origin.contains("notes.zip"), "{origin}");
    }

    #[test]
    fn a_windows_1252_text_file_with_an_archive_name_imports_with_both_warnings() {
        let note = raw(&zip("caf\u{e9}.zip", b"Caf\xe9 au lait\n")).remove(0);
        assert!(note.contains("reading the .zip file failed") && note.contains("not valid UTF-8; read as Windows-1252"), "{note}");
    }

    #[test]
    fn a_file_that_is_not_text_throughout_keeps_the_reader_s_reason() {
        // A real zip cut short: deflated data and no directory.
        let real = zip_of(&[("a.txt", &b"alpha beta gamma ".repeat(200))]);
        let cut = &real[..real.len() / 2];
        assert!(raw(&zip("cut.zip", cut))[0].starts_with("!damaged or not a zip file"), "{:?}", raw(&zip("cut.zip", cut)));
        // Text for the first 8 KB, binary after.
        let mut late = vec![b'a'; formats::SNIFF_BYTES + 1000];
        late.extend([1u8; 400]);
        assert!(raw(&zip("late.zip", &late))[0].starts_with("!damaged or not a zip file"));
        // Text, but more than a note holds: not read whole.
        let big = vec![b'a'; MAX_TEXT_BYTES as usize + 1];
        assert!(raw(&zip("big.zip", &big))[0].starts_with("!damaged or not a zip file"));
        // Empty, or nothing but white space.
        assert!(raw(&zip("empty.zip", b""))[0].starts_with("!damaged or not a zip file"));
        assert!(raw(&zip("blank.zip", b" \n\t\n"))[0].starts_with("!damaged or not a zip file"));
    }

    #[test]
    fn archives_refused_on_purpose_are_not_tried_as_text() {
        let fixture = |name: &str| std::fs::read(format!("{}/tests/fixtures/import/archive/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let refused = |rel: &str, bytes: &[u8]| {
            let mut context = Context::new(&[], 0);
            matches!(read_zip(Path::new(rel), Cursor::new(bytes), bytes.len() as u64, &mut context), Err(Failure::Refused(_)))
        };
        for name in ["locked.zip", "bomb.zip", "traversal.zip", "pictures.zip"] {
            assert!(refused(name, &fixture(name)), "{name}");
        }
        let many: Vec<(String, &[u8])> = (0..=MAX_ENTRIES).map(|i| (format!("{i}.txt"), &b"x"[..])).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        assert!(refused("many.zip", &zip_of(&many)));
        let deep = "a/".repeat(MAX_FOLDER_DEPTH) + "x.txt";
        assert!(refused("deep.zip", &zip_of(&[(deep.as_str(), b"x")])));
        // What could not be parsed is the one failure that is tried as text.
        let mut context = Context::new(&[], 0);
        assert!(matches!(read_zip(Path::new("a.zip"), Cursor::new(TEXT), TEXT.len() as u64, &mut context), Err(Failure::Damaged(_))));
    }
}
