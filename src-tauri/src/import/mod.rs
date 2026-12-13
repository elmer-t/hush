//! Importing a folder of notes (an Obsidian vault, or an old archive).
//!
//! Best effort: every file that turns out to be text is imported. Markdown and plain
//! text are cleaned (HTML, hard wraps), HTML and RTF documents are converted first,
//! and data files are kept verbatim in a code block. Each note then goes
//! through the label rules and gets frontmatter for what they found. Document formats
//! (Word, PDF, …) are judged by their content: one that holds RTF, HTML or plain text is
//! imported, a binary one is counted in the report under the format found. System and
//! code files (stylesheets, scripts, configuration) are ignored by extension.
//!
//! A dry run does all of that and reports
//! what would happen; a real run also writes the notes in batches. The source folder
//! is only ever read.

mod ansi;
mod archive;
mod book;
pub mod clean;
mod dates;
mod doc;
mod document;
mod documents;
mod docx;
mod epub;
pub mod formats;
mod mail;
mod mobi;
mod odt;
mod pdf;
mod rtf;
pub mod rules;
mod salvage;
mod xml;
mod zipfile;

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, UNIX_EPOCH};

use serde::Serialize;

use crate::db::{self, NewNote};
use crate::markdown;
use crate::session::{Session, SessionError};
use document::Failure;
use formats::Format;
use rules::{AUTHOR_EMAIL_KEY, CompiledRule, RuleInput};

pub use dates::parse_loose_date;

/// Files read and converted per round. Their notes are written in as many
/// transactions as [`INSERT_BUDGET`] takes.
pub const BATCH_SIZE: usize = 2_000;
/// How long a write transaction keeps inserting. Committing then takes about as long
/// again (the full-text index writes out what it buffered), so a transaction holds the
/// vault about 1 s: the longest the UI waits for it during an import.
pub const INSERT_BUDGET: Duration = Duration::from_millis(500);
/// Batches read ahead of the one being written. Bounds memory at any import size.
const QUEUED_BATCHES: usize = 2;
/// Text of prepared notes that may wait to be written before no new file is started.
/// Before archives a batch was bounded by its files; an archive can hold 256 MB of notes.
const MAX_HELD_BYTES: u64 = 256 * 1024 * 1024;
/// Gap between write transactions. The vault mutex isn't fair: without a gap the import
/// takes it back before a waiting UI command wakes.
const WRITE_PAUSE: Duration = Duration::from_millis(5);
/// Bigger "text" files are almost certainly not notes (logs, data dumps).
pub const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;
/// The report's name for the `<page>_files` folders browsers save next to a web page.
const PAGE_ASSETS: &str = "web page assets";
/// The report lists this many warnings, skipped files and folders at most; the
/// `*_count` fields have the totals. Uncapped, re-previewing 100k files that are
/// already in the vault gave a 14 MB report.
const MAX_REPORTED: usize = 2000;
const SAMPLE_COUNT: usize = 20;
const SAMPLE_MAX_BYTES: usize = 6000;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error("could not read the source folder: {0}")]
    Source(std::io::Error),
}

impl From<db::Error> for ImportError {
    fn from(e: db::Error) -> Self {
        Self::Session(e.into())
    }
}

/// A file ready to be written as a note.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// Relative to the source folder, with `/` separators.
    pub path: String,
    pub folder: String,
    pub title: String,
    pub body: String,
    pub created_at: i64,
    pub created_from: CreatedFrom,
    pub updated_at: i64,
    pub warnings: Vec<String>,
    /// The decoded text before any change, for dry-run samples.
    pub original: String,
    /// The file's lowercased extension, `""` if none.
    pub extension: String,
}

#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
    /// Not text, or a format that can't be read yet.
    #[error("format not supported yet")]
    Unsupported,
    /// A document in a format that can't be read yet, named after its content.
    #[error("{0}, not supported yet")]
    UnsupportedDocument(String),
    #[error("too large to import as text ({:.1} MB)", *.0 as f64 / 1_048_576.0)]
    TooLarge(u64),
    /// A document a reader knows but could not read: damaged, password-protected, ….
    #[error("{0}")]
    Unreadable(String),
}

/// Where a note's creation date came from, in order of precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatedFrom {
    Rule,
    Frontmatter,
    FileName,
    /// The creation date a document (Word, OpenDocument, …) carries inside.
    Document,
    Modified,
}

#[derive(Debug, Default)]
pub struct Scan {
    /// Every candidate file, relative to the source folder, sorted. Hidden files and
    /// folders are left out.
    pub files: Vec<PathBuf>,
    /// Files in `<page>_files` folders next to a saved web page: styles, scripts and
    /// images that belong to the page rather than being notes. Such a folder with
    /// documents in it (Markdown, text, HTML, RTF) is scanned like any other.
    pub page_assets: usize,
    /// System and code files (stylesheets, scripts, configuration) outside such
    /// folders: never notes, so they are left out by extension without being opened.
    pub ignored: usize,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub dry_run: bool,
    /// The vault folder the notes go under (normalised); `""` for the vault root.
    pub target: String,
    /// Notes already in the target folder and its subfolders before this run, so the
    /// import merges into them. Always 0 for the vault root.
    pub existing_in_target: usize,
    pub files: usize,
    /// Notes written, or that would be written in a dry run.
    pub imported: usize,
    /// Files that weren't imported, in source order, at most [`MAX_REPORTED`]. Files
    /// that couldn't be read are listed before those that already exist, so a few
    /// errors aren't lost among thousands of notes imported earlier.
    pub skipped: Vec<FileMessage>,
    pub skipped_count: usize,
    /// How many of the skipped files were left out because a note with that folder and
    /// title already exists.
    pub already_exist: usize,
    /// The folders notes were (or would be) written to, with how many, sorted. At most
    /// [`MAX_REPORTED`]: the ones with the most notes.
    pub folders: Vec<FolderCount>,
    pub folder_count: usize,
    pub warnings: Vec<FileMessage>,
    pub warning_count: usize,
    pub ambiguous_links: Vec<AmbiguousLink>,
    /// Before/after pairs of changed files (dry run only).
    pub samples: Vec<Sample>,
    /// Files left out because their format can't be read yet, by format, most common
    /// first: by extension, or for a document by the format its content showed.
    pub unsupported: Vec<FormatCount>,
    /// System and code files (stylesheets, scripts, configuration) left out by
    /// extension without being opened. Not part of `skipped` or `unsupported`.
    pub ignored: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FormatCount {
    /// `.png`, `no extension`, or for a document the format found: `Word document`, …
    pub format: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FolderCount {
    pub folder: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileMessage {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AmbiguousLink {
    /// The linking note, as `folder/title`.
    pub note: String,
    pub target: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sample {
    pub path: String,
    /// The note's folder in the vault, target prefix included.
    pub folder: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

/// A folder tree to scan: a folder on disk, or the directory of an archive.
pub(crate) trait Tree {
    /// The names in `dir` (relative to the top, `""` for the top itself), sorted, and
    /// whether each is a folder.
    fn list(&self, dir: &Path) -> std::io::Result<Vec<(OsString, bool)>>;
}

struct Disk<'a>(&'a Path);

impl Tree for Disk<'_> {
    fn list(&self, dir: &Path) -> std::io::Result<Vec<(OsString, bool)>> {
        let mut entries = fs::read_dir(self.0.join(dir))?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        // A hidden entry is left out whatever it is: its type is not asked for.
        entries.iter().map(|e| Ok((e.file_name(), !is_hidden(&e.file_name()) && e.file_type()?.is_dir()))).collect()
    }
}

fn is_hidden(name: &OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

/// Finds the files to import, skipping hidden files and folders (such as `.obsidian`).
pub fn scan(root: &Path) -> std::io::Result<Scan> {
    scan_tree(&Disk(root))
}

/// [`scan`] on any tree.
pub(crate) fn scan_tree(tree: &dyn Tree) -> std::io::Result<Scan> {
    fn walk(tree: &dyn Tree, dir: &Path, scan: &mut Scan, assets: bool) -> std::io::Result<()> {
        let entries = tree.list(dir)?;
        // Lossy names are for comparing only: the path keeps the name as it is on disk.
        let names: HashSet<String> = entries.iter().map(|(name, _)| name.to_string_lossy().to_lowercase()).collect();
        for (name, is_dir) in &entries {
            if is_hidden(name) {
                continue;
            }
            let path = dir.join(name);
            if *is_dir {
                if assets || !is_page_assets(&name.to_string_lossy(), &names) {
                    walk(tree, &path, scan, assets)?;
                    continue;
                }
                // Browsers fill `<page>_files` with styles, scripts and images. One that
                // holds documents is an ordinary folder that happens to have that name.
                let mut inner = Scan::default();
                walk(tree, &path, &mut inner, false)?;
                if inner.files.iter().any(|f| formats::is_document(f)) {
                    scan.files.extend(inner.files);
                    scan.page_assets += inner.page_assets;
                    scan.ignored += inner.ignored;
                } else {
                    scan.page_assets += inner.files.len() + inner.page_assets + inner.ignored;
                }
            } else if assets {
                scan.page_assets += 1;
            } else if formats::ignored(&path) {
                scan.ignored += 1;
            } else {
                scan.files.push(path);
            }
        }
        Ok(())
    }
    let mut scan = Scan::default();
    walk(tree, Path::new(""), &mut scan, false)?;
    Ok(scan)
}

/// `page_files` next to `page.html` (or `.htm`), as browsers save a complete page.
/// [`scan`] still imports it when it holds documents.
fn is_page_assets(dir: &str, siblings: &HashSet<String>) -> bool {
    let Some(page) = dir.strip_suffix("_files") else { return false };
    let page = page.to_lowercase();
    ["html", "htm", "xhtml", "shtml"].iter().any(|ext| siblings.contains(&format!("{page}.{ext}")))
}

/// The frontmatter field with the name of the file a note was imported from, as it
/// was on disk. For a file out of an archive: the archive's name, then the file's.
pub const IMPORTED_FROM_KEY: &str = "imported_from";
/// The frontmatter field with the [`Route`] that made the note.
pub const IMPORTED_AS_KEY: &str = "imported_as";

/// Which reader made a note: one value per way through [`read_source`] and
/// [`prepare_entries`]. It goes by what the file holds, not by its extension: a `.doc`
/// that holds RTF is [`Route::Rtf`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Route {
    Markdown,
    Text,
    Html,
    Rtf,
    /// A data file kept verbatim in a code block.
    Code,
    Docx,
    Odt,
    /// A Word binary file of Word 97 or later that the Word reader took.
    Word,
    /// One in the older format of Word 6 and Word 95.
    Word6,
    Pdf,
    Mail,
    WebArchive,
    /// An `.ans` screen.
    DosText,
    Epub,
    Mobipocket,
    Kf8,
    /// A PalmDoc text.
    Palm,
    /// Text salvaged from a format without a reader, named by the file's signature.
    Salvage(salvage::Kind),
    /// A whole file read as text after the reader its name or signature sent it to
    /// could not parse it: a text file with the wrong extension.
    RawText,
}

impl Route {
    /// The value written to the note. Notes hold these: a value is never changed.
    pub fn as_str(self) -> &'static str {
        match self {
            Route::Markdown => "markdown",
            Route::Text => "text",
            Route::Html => "html",
            Route::Rtf => "rtf",
            Route::Code => "code",
            Route::Docx => "docx",
            Route::Odt => "odt",
            Route::Word => "word",
            Route::Word6 => "word-6-95",
            Route::Pdf => "pdf",
            Route::Mail => "mail",
            Route::WebArchive => "web-archive",
            Route::DosText => "dos-text",
            Route::Epub => "epub",
            Route::Mobipocket => "mobipocket",
            Route::Kf8 => "kf8",
            Route::Palm => "palm",
            Route::Salvage(salvage::Kind::WordPerfect) => "salvage-wordperfect",
            Route::Salvage(salvage::Kind::Write) => "salvage-write",
            Route::Salvage(salvage::Kind::Word2) => "salvage-word2",
            Route::Salvage(salvage::Kind::Ole) => "salvage-ole",
            Route::RawText => "raw-text",
        }
    }
}

/// What a file holds, read and ready to become a note.
enum Source {
    /// Text in a format the importer cleans or converts itself. `original` is decoded.
    /// `raw` when a reader failed on it first: see [`raw_text`].
    Text { format: Format, original: String, warnings: Vec<String>, raw: bool },
    /// A document a reader converted to Markdown.
    Document(Route, document::Document),
}

/// The name of the file at `rel`, as [`IMPORTED_FROM_KEY`] holds it.
pub(crate) fn file_name(rel: &Path) -> String {
    rel.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What one file gave: a note, or why not. `rel` is the file, or for a file out of an
/// archive the path it would have had if the archive were a folder.
pub struct Entry {
    pub rel: PathBuf,
    pub result: Result<Prepared, PrepareError>,
}

/// What one file on disk gave: one entry, or for an archive one per file read from it.
pub struct FileEntries {
    pub entries: Vec<Entry>,
    /// System and code files left out of an archive, as [`Scan::ignored`].
    pub ignored: usize,
    /// Files of saved web pages left out of an archive, as [`Scan::page_assets`].
    pub page_assets: usize,
}

impl FileEntries {
    /// The files this stands for in the report: an archive is the files in it.
    fn files(&self) -> usize {
        self.entries.len() + self.ignored + self.page_assets
    }

    /// Bytes of text held until the notes are written.
    fn held_bytes(&self) -> u64 {
        self.entries.iter().filter_map(|e| e.result.as_ref().ok()).map(|p| (p.body.len() + p.original.len()) as u64).sum()
    }
}

/// Reads and converts one file, which for an archive (`.zip`, `.gz`) gives an entry
/// per file inside it, and for a book (`.epub`) one per chapter.
pub fn prepare_entries(root: &Path, rel: &Path, rules: &[CompiledRule]) -> FileEntries {
    let one = |result| FileEntries { entries: vec![Entry { rel: rel.to_path_buf(), result }], ignored: 0, page_assets: 0 };
    if !archive::is_archive(rel) {
        return one(prepare(root, rel, rules));
    }
    let opened = File::open(root.join(rel)).and_then(|file| Ok((file.metadata()?, file)));
    let (meta, mut file) = match opened {
        Ok(opened) => opened,
        Err(e) => return one(Err(e.into())),
    };
    if mobi::has_extension(rel) {
        // The header says whether this is a book: a `.pdb` of debug symbols is not read whole.
        let mut bytes = Vec::with_capacity(mobi::HEADER_BYTES);
        if let Err(e) = (&mut file).take(mobi::HEADER_BYTES as u64).read_to_end(&mut bytes) {
            return one(Err(e.into()));
        }
        let whole = match mobi::kind(&bytes) {
            mobi::Kind::Mobi | mobi::Kind::PalmDoc => {
                if meta.len() > documents::MAX_SOURCE_BYTES {
                    return one(Err(PrepareError::Unreadable(documents::source_too_large(meta.len()))));
                }
                true
            }
            // No book behind a book's name: maybe text, which is read whole to tell.
            mobi::Kind::Other => !matches!(formats::extension(rel).as_str(), "pdb" | "prc") && meta.len() <= MAX_TEXT_BYTES,
            mobi::Kind::Unread(_) => false,
        };
        if whole {
            if let Err(e) = file.read_to_end(&mut bytes) {
                return one(Err(e.into()));
            }
        }
        let entries = archive::expand_palm(rel, &[], &bytes, meta.len(), modified_ms(&meta), rules, &mut 0);
        return FileEntries { entries, ignored: 0, page_assets: 0 };
    }
    let mut context = archive::Context::new(rules, modified_ms(&meta));
    let file = std::io::BufReader::new(file);
    let entries = match formats::extension(rel).as_str() {
        "gz" => archive::expand_gz(rel, file, meta.len(), &mut context),
        _ => archive::expand_zip(rel, file, meta.len(), &mut context),
    };
    FileEntries { entries, ignored: context.ignored, page_assets: context.page_assets }
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or_else(db::now_ms, |d| d.as_millis() as i64)
}

/// Reads and converts one file. Pure apart from reading the file. An archive is not
/// a note: see [`prepare_entries`].
pub fn prepare(root: &Path, rel: &Path, rules: &[CompiledRule]) -> Result<Prepared, PrepareError> {
    if formats::never_text(rel) {
        return Err(PrepareError::Unsupported);
    }
    // Opened once: on Windows every open also waits for the virus scanner.
    let mut file = File::open(root.join(rel))?;
    let meta = file.metadata()?;
    let source = read_source(rel, &mut file, meta.len())?;
    // Closed before the cleaning and the rules, which take longer than the read.
    drop(file);
    Ok(finish(rel, &[file_name(rel)], modified_ms(&meta), rules, source))
}

/// [`prepare`] on a file that is open, or on the bytes of a file out of an archive.
/// `archives` are the names of the archives it is in, outermost first.
pub(crate) fn prepare_from<R: Read + Seek>(
    rel: &Path,
    archives: &[String],
    file: &mut R,
    len: u64,
    modified: i64,
    rules: &[CompiledRule],
) -> Result<Prepared, PrepareError> {
    let source = read_source(rel, file, len)?;
    Ok(finish(rel, &origin(archives, rel), modified, rules, source))
}

/// The files a note came out of, outermost first: `archives`, then the file at `rel`.
pub(crate) fn origin(archives: &[String], rel: &Path) -> Vec<String> {
    archives.iter().cloned().chain([file_name(rel)]).collect()
}

/// What the file at `rel` holds, or why it gives no note.
fn read_source<R: Read + Seek>(rel: &Path, file: &mut R, len: u64) -> Result<Source, PrepareError> {
    if formats::never_text(rel) {
        return Err(PrepareError::Unsupported);
    }
    // The start first: it tells text from binary, so a Word file or a PDF behind a
    // document extension is not read whole just to be turned down.
    let mut bytes = Vec::with_capacity(formats::SNIFF_BYTES);
    (&mut *file).take(formats::SNIFF_BYTES as u64).read_to_end(&mut bytes)?;
    // An `.ans` screen ends in a record with zero bytes, which looks binary.
    let is_ans = formats::extension(rel) == "ans";
    let source = match formats::sniff(rel, &bytes).or(is_ans.then_some(Format::Text)) {
        Some(format) => {
            let wrapped = formats::wrapped(rel, &bytes, format);
            // A message is mostly its attachments: the cap on text is for its text.
            let is_mime = matches!(wrapped, Some(formats::Wrapped::Mail | formats::Wrapped::WebArchive));
            if is_mime && len > documents::MAX_SOURCE_BYTES {
                return Err(PrepareError::Unreadable(documents::source_too_large(len)));
            }
            if !is_mime && len > MAX_TEXT_BYTES {
                return Err(PrepareError::TooLarge(len));
            }
            bytes.reserve((len as usize).saturating_sub(bytes.len()));
            file.read_to_end(&mut bytes)?;
            let converted = match wrapped {
                Some(formats::Wrapped::Mail) => mail::convert(&bytes, false).map(|d| (Route::Mail, d)),
                Some(formats::Wrapped::WebArchive) => mail::convert(&bytes, true).map(|d| (Route::WebArchive, d)),
                Some(formats::Wrapped::Ansi) => Some((Route::DosText, ansi::convert(&bytes))),
                None => None,
            };
            match converted {
                Some((_, Ok(document))) if document.markdown.len() as u64 > MAX_TEXT_BYTES => {
                    return Err(PrepareError::TooLarge(document.markdown.len() as u64));
                }
                Some((route, Ok(document))) => Source::Document(route, document),
                Some((_, Err(reason))) => return Err(PrepareError::Unreadable(reason)),
                // No message in it after all: the text it is.
                None if len > MAX_TEXT_BYTES => return Err(PrepareError::TooLarge(len)),
                None => {
                    let (original, encoding_warning) = formats::decode(bytes);
                    Source::Text { format, original, warnings: encoding_warning.into_iter().collect(), raw: false }
                }
            }
        }
        None => match documents::convert(rel, &bytes, file, len) {
            Some(Ok((_, document))) if document.markdown.len() as u64 > MAX_TEXT_BYTES => {
                return Err(PrepareError::TooLarge(document.markdown.len() as u64));
            }
            Some(Ok((route, document))) => Source::Document(route, document),
            Some(Err(failure)) => {
                // A PDF's signature is printable, so a PDF cut off near its start reads
                // as text: its source would make a note of noise.
                let may_be_text = len <= MAX_TEXT_BYTES && !bytes.starts_with(formats::PDF_MAGIC);
                let whole = if may_be_text { read_whole(file, len) } else { None };
                return whole.and_then(|bytes| raw_text(rel, bytes, &failure)).ok_or_else(|| PrepareError::Unreadable(failure.into_reason()));
            }
            None => {
                return Err(match formats::document_kind(rel, &bytes) {
                    Some(kind) => PrepareError::UnsupportedDocument(kind),
                    None => PrepareError::Unsupported,
                });
            }
        },
    };
    Ok(source)
}

/// The whole of a file of `len` bytes, from its start; `None` when it can't be read.
fn read_whole<R: Read + Seek>(file: &mut R, len: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(len.min(MAX_TEXT_BYTES) as usize);
    file.seek(std::io::SeekFrom::Start(0)).ok()?;
    (&mut *file).take(MAX_TEXT_BYTES + 1).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The file at `rel`, whose reader failed with `failure`, as plain text: when the
/// reader could not parse it (not when it refused a real file), and the whole file,
/// `bytes`, is text up to [`MAX_TEXT_BYTES`]. A file's extension is often wrong.
fn raw_text(rel: &Path, bytes: Vec<u8>, failure: &Failure) -> Option<Source> {
    if !matches!(failure, Failure::Damaged(_)) || bytes.len() as u64 > MAX_TEXT_BYTES {
        return None;
    }
    let format = formats::whole_text(&bytes)?;
    let (original, encoding_warning) = formats::decode(bytes);
    if original.trim().is_empty() {
        return None;
    }
    let ext = formats::extension(rel);
    let file = if ext.is_empty() { "the file".to_string() } else { format!("the .{ext} file") };
    let mut warnings = vec![format!("imported as raw text: reading {file} failed: {failure}")];
    warnings.extend(encoding_warning);
    Some(Source::Text { format, original, warnings, raw: true })
}

/// [`raw_text`] for a file whose `bytes` are all `len` of it, out of an archive or
/// on disk, as an entry: the note, or the reader's own reason when it is not text.
/// `archives` and `modified` as for [`prepare_from`].
pub(crate) fn raw_text_entry(
    rel: &Path,
    archives: &[String],
    bytes: Option<Vec<u8>>,
    modified: i64,
    rules: &[CompiledRule],
    failure: Failure,
) -> Entry {
    let source = bytes.and_then(|bytes| raw_text(rel, bytes, &failure));
    let result = match source {
        Some(source) => Ok(finish(rel, &origin(archives, rel), modified, rules, source)),
        None => Err(PrepareError::Unreadable(failure.into_reason())),
    };
    Entry { rel: rel.to_path_buf(), result }
}

/// The note for a file that was read: title, folder, rules, frontmatter and dates.
/// `origin` is what [`IMPORTED_FROM_KEY`] gets: see [`origin`].
fn finish(rel: &Path, origin: &[String], modified: i64, rules: &[CompiledRule], source: Source) -> Prepared {
    let (format, route, original, text, mut warnings, document) = match source {
        Source::Text { format, original, mut warnings, raw } => {
            let (text, route) = to_text(format, &original, &mut warnings);
            let route = if raw { Route::RawText } else { route };
            (Some(format), route, original, text, warnings, document::Document::default())
        }
        // There is no text "before": the source is not text.
        Source::Document(route, mut d) => {
            (None, route, String::new(), std::mem::take(&mut d.markdown), std::mem::take(&mut d.warnings), d)
        }
    };
    let has_frontmatter = matches!(format, Some(Format::Markdown | Format::Text));

    let path = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    let folder = markdown::normalize_folder(&rel.parent().map(|p| p.to_string_lossy()).unwrap_or_default());
    let stem = rel.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // A reader's Markdown has no frontmatter of its own, and neither has converted HTML
    // or RTF: a first line of dashes is text. Every note gets frontmatter, so left as
    // it is the text up to the next such line would be taken for it.
    let converted = matches!(format, None | Some(Format::Html | Format::Rtf));
    let text = if converted && text.starts_with("---") { format!("\\{text}") } else { text };

    let (yaml, content_start) = match markdown::split_frontmatter(&text).filter(|_| has_frontmatter) {
        Some((yaml, end)) => {
            if !markdown::frontmatter_is_valid(yaml) {
                warnings.push("frontmatter is not valid YAML; it was kept but not read".into());
            }
            (yaml, end)
        }
        None => ("", 0),
    };
    let found = rules::apply(rules, &RuleInput { file_name: &stem, frontmatter: yaml, content: &text[content_start..] });
    warnings.extend(found.warnings.iter().cloned());

    // A message called `00012.eml` is better known by its subject. The rules and the
    // date in the name went by the real file name.
    let named = if found.file_name.is_empty() { &stem } else { &found.file_name };
    let named = match &document.title {
        Some(title) if says_nothing(named) => title,
        _ => named,
    };
    let title = sanitize_title(named, &mut warnings);
    let content = match format {
        Some(Format::Code(lang)) => formats::fenced(&found.content, lang),
        Some(_) => {
            let (content, clean_warnings) = clean::clean(&found.content);
            warnings.extend(clean_warnings);
            content
        }
        // A reader wrote this Markdown: there is no HTML to drop or wrapping to undo.
        None => found.content.clone(),
    };

    let (mut body, parsed) = with_found_fields(&text[..content_start], &content, &found, &folder);
    let own = |key: &str| document.fields.iter().any(|(k, _)| *k == key);
    if document.fields_win && own("author") && !own(AUTHOR_EMAIL_KEY) {
        // A rule's address belongs to the rule's author, not to this one.
        body = markdown::set_frontmatter_field(&body, AUTHOR_EMAIL_KEY, &[]);
    }
    for (key, value) in document.fields {
        // What a rule found for the same field stays, unless the document knows better.
        if document.fields_win || !markdown::frontmatter_has_field(&body, key) {
            body = markdown::set_frontmatter_field(&body, key, &[value]);
        }
    }
    // Last, so neither a rule nor the file's own frontmatter has a say in them.
    let origin: Vec<String> = origin.iter().map(|name| name.replace(char::is_control, " ")).collect();
    body = markdown::set_frontmatter_text(&body, IMPORTED_FROM_KEY, &origin);
    body = markdown::set_frontmatter_field(&body, IMPORTED_AS_KEY, &[route.as_str().to_string()]);
    let (created_at, created_from) = match document.created_at {
        Some(ms) if document.fields_win => {
            if found.created_at.is_some() {
                body = markdown::set_frontmatter_field(&body, "created", &[dates::format_date(ms)]);
            }
            (ms, CreatedFrom::Document)
        }
        document_created => created_date(&found, &parsed, &stem, document_created, modified),
    };

    Prepared {
        path,
        folder,
        title,
        body,
        created_at,
        created_from,
        updated_at: modified,
        warnings,
        original,
        extension: formats::extension(rel),
    }
}

/// The text of a decoded file, and the route that gave it: Markdown, text and code as
/// they are; HTML and RTF converted.
fn to_text(format: Format, original: &str, warnings: &mut Vec<String>) -> (String, Route) {
    match format {
        Format::Markdown => (original.to_string(), Route::Markdown),
        Format::Text => (original.to_string(), Route::Text),
        Format::Code(_) => (original.to_string(), Route::Code),
        Format::Html => {
            let (md, w) = clean::html_document(original);
            warnings.extend(w);
            (md, Route::Html)
        }
        Format::Rtf => match rtf::to_text(original) {
            Some(text) => (text, Route::Rtf),
            None => {
                warnings.push("not a valid RTF document; imported as text".into());
                (original.to_string(), Route::Text)
            }
        },
    }
}

/// The note body: `frontmatter` (the file's own, or empty) and `content`, with what the
/// rules found written into the frontmatter. Also what the body parsed to before that.
fn with_found_fields(frontmatter: &str, content: &str, found: &rules::RuleOutput, folder: &str) -> (String, markdown::Parsed) {
    let mut body = format!("{frontmatter}{content}");
    let parsed = markdown::parse(&body);
    let mut set = |key: &str, values: &[String]| body = markdown::set_frontmatter_field(&body, key, values);
    if let Some(author) = &found.author {
        set("author", std::slice::from_ref(author));
    }
    if let Some(email) = &found.author_email {
        set(AUTHOR_EMAIL_KEY, std::slice::from_ref(email));
    }
    let topic = found.topic.clone().or_else(|| match &parsed.topic {
        Some(_) => None,
        None => folder.split('/').next().filter(|f| !f.is_empty()).map(str::to_string),
    });
    if let Some(topic) = topic {
        set("topic", &[topic]);
    }
    if !found.tags.is_empty() {
        let mut tags = parsed.frontmatter_tags.clone();
        for tag in &found.tags {
            if !tags.contains(tag) {
                tags.push(tag.clone());
            }
        }
        set("tags", &tags);
    }
    for (key, values) in &found.attributes {
        set(key, values);
    }
    if let Some(ms) = found.created_at {
        set("created", &[dates::format_date(ms)]);
    }
    (body, parsed)
}

/// When the note was created: the rules, else the frontmatter, else a date in the file
/// name, else the date a document carries inside, else the file's modified time.
fn created_date(
    found: &rules::RuleOutput,
    parsed: &markdown::Parsed,
    stem: &str,
    document: Option<i64>,
    modified: i64,
) -> (i64, CreatedFrom) {
    if let Some(ms) = found.created_at {
        (ms, CreatedFrom::Rule)
    } else if let Some(ms) = parsed.created_at {
        (ms, CreatedFrom::Frontmatter)
    } else if let Some(ms) = dates::date_in_name(stem) {
        (ms, CreatedFrom::FileName)
    } else if let Some(ms) = document {
        (ms, CreatedFrom::Document)
    } else {
        (modified, CreatedFrom::Modified)
    }
}

/// Whether a file name is a number or a stock name, so that a document's own title
/// makes the better one: `00012`, `3fa9c2e1`, `message`, `msg-12`.
fn says_nothing(stem: &str) -> bool {
    let letters: String = stem.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect();
    // An id in hex: one word of at least six hex digits, a digit among them.
    let hex = stem.len() >= 6 && stem.chars().all(|c| c.is_ascii_hexdigit()) && stem.chars().any(|c| c.is_ascii_digit());
    letters.is_empty() || hex || matches!(letters.as_str(), "msg" | "message" | "mail" | "email" | "noname" | "untitled" | "unknown")
}

/// Replaces characters titles can't hold (they would break links or paths).
fn sanitize_title(title: &str, warnings: &mut Vec<String>) -> String {
    let clean = replace_title_chars(title);
    if clean != title {
        warnings.push(format!("title changed to '{clean}': titles can't contain [ ] # | / \\"));
    }
    clean
}

/// The character replacement of [`sanitize_title`], without its warning.
fn replace_title_chars(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| match c {
            '[' => '(',
            ']' => ')',
            '/' | '\\' | '|' => '-',
            '#' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() { "Untitled".to_string() } else { clean }
}

/// Decodes `#` followed by four hex digits into that character, as some site
/// downloaders save a URL's `?`: `html#003Fs=2` becomes `html?s=2`. A `#` that isn't
/// followed by four hex digits, or that would decode to a control character, is kept.
fn decode_hash_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('#') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let decoded = after
            .get(..4)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32)
            .filter(|c| !c.is_control());
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &after[4..];
            }
            None => {
                out.push('#');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The import target suggested for a source folder: the folder's own name, so
/// `D:\Archive\OldVault` goes under `OldVault`. `""` (the vault root) for a drive root.
/// Splits on both separators, so it gives the same answer on every platform.
pub fn suggest_target(source: &str) -> String {
    let name = source.split(['/', '\\']).map(str::trim).rfind(|s| !s.is_empty()).unwrap_or("");
    if name.ends_with(':') { String::new() } else { name.to_string() }
}

/// The vault folder of an imported file: `target` followed by its folder relative to
/// the source. An empty target is the vault root.
pub fn target_folder(target: &str, relative: &str) -> String {
    markdown::normalize_folder(&format!("{target}/{relative}"))
}

/// Imports (or, with `dry_run`, previews importing) the files under `source` into the
/// open vault under the folder `target` (`""` for the root), using the vault's rules.
/// Writes happen in transactions of at most [`BATCH_SIZE`] notes or [`INSERT_BUDGET`],
/// with the vault set up for bulk writes meanwhile; `cancel` is checked between
/// transactions.
pub fn run(
    session: &Session,
    source: &Path,
    target: &str,
    dry_run: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<ImportReport, ImportError> {
    let vault_path = session.path().ok_or(SessionError::Locked)?;
    let rules = on_vault(session, &vault_path, |v| v.import_rules())?;
    let rules = rules
        .iter()
        .map(|r| r.compile().map_err(db::Error::InvalidRule))
        .collect::<Result<Vec<_>, _>>()?;
    let scan = scan(source).map_err(ImportError::Source)?;
    let total = scan.files.len();
    let target = markdown::normalize_folder(target);
    let existing_in_target =
        if target.is_empty() { 0 } else { on_vault(session, &vault_path, |v| v.count_in_folder(&target))? };
    let mut writer = Writer::new(session, &vault_path, target, dry_run, cancel);
    writer.report.existing_in_target = existing_in_target;
    writer.report.files = total + scan.page_assets + scan.ignored;
    writer.report.ignored = scan.ignored;
    if scan.page_assets > 0 {
        writer.unsupported.insert(PAGE_ASSETS.into(), scan.page_assets);
    }
    progress(Progress { done: 0, total });

    if !dry_run {
        on_vault(session, &vault_path, |v| v.set_bulk_writes(true))?;
    }
    // Files are read and converted on worker threads, a few batches ahead of the
    // writes; results come back in file order, so the report is the same as reading
    // them one by one.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let stop = AtomicBool::new(false);
    let stopped = || cancel.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed);
    let held = AtomicU64::new(0);
    let (ready, prepared) = mpsc::sync_channel(QUEUED_BATCHES);
    let written = std::thread::scope(|s| {
        s.spawn(|| prepare_all(source, &scan.files, &rules, threads, &stopped, &held, ready));
        let written = writer.write_all(total, prepared, &held, &mut progress);
        stop.store(true, Ordering::Relaxed);
        written
    });
    if !dry_run {
        // Also after a failure; if the vault locked meanwhile, opening it again resets it.
        let _ = on_vault(session, &vault_path, |v| v.set_bulk_writes(false));
    }
    written?;

    let (mut report, imported_ids) = writer.finish();
    if !dry_run && !imported_ids.is_empty() {
        report.ambiguous_links = on_vault(session, &vault_path, |v| v.ambiguous_links(&imported_ids))?
            .into_iter()
            .map(|(note, target)| AmbiguousLink { note, target })
            .collect();
    }
    Ok(report)
}

/// What [`prepare_batch`] returns: what each file gave, in file order.
type PreparedBatch = Vec<FileEntries>;

/// Prepares `files` a batch at a time and sends each batch to `ready`, until `stopped`
/// or the receiver is gone. A batch is up to [`BATCH_SIZE`] files, and fewer when its
/// text reaches [`MAX_HELD_BYTES`]; the next one waits until `held` is below that.
fn prepare_all(
    source: &Path,
    files: &[PathBuf],
    rules: &[CompiledRule],
    threads: usize,
    stopped: &(dyn Fn() -> bool + Sync),
    held: &AtomicU64,
    ready: mpsc::SyncSender<PreparedBatch>,
) {
    let mut start = 0;
    while start < files.len() {
        // The writer brings `held` down as it writes the batches sent before.
        while held.load(Ordering::Relaxed) >= MAX_HELD_BYTES {
            if stopped() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let end = (start + BATCH_SIZE).min(files.len());
        let Some(results) = prepare_batch(source, &files[start..end], rules, threads, stopped, held) else { break };
        start += results.len();
        if ready.send(results).is_err() {
            break;
        }
    }
}

/// Writes the prepared batches of one import and builds its report.
struct Writer<'a> {
    session: &'a Session,
    vault_path: &'a Path,
    target: String,
    dry_run: bool,
    cancel: &'a AtomicBool,
    report: ImportReport,
    folders: BTreeMap<String, usize>,
    skipped: Skipped,
    unsupported: BTreeMap<String, usize>,
    imported_ids: Vec<i64>,
    /// (folder, title) of every note this import creates, lowercased, to keep them apart.
    planned: HashSet<(String, String)>,
}

impl<'a> Writer<'a> {
    fn new(session: &'a Session, vault_path: &'a Path, target: String, dry_run: bool, cancel: &'a AtomicBool) -> Self {
        let report = ImportReport { dry_run, target: target.clone(), ..Default::default() };
        Self {
            session,
            vault_path,
            target,
            dry_run,
            cancel,
            report,
            folders: BTreeMap::new(),
            skipped: Skipped::default(),
            unsupported: BTreeMap::new(),
            imported_ids: Vec::new(),
            planned: HashSet::new(),
        }
    }

    /// Writes `files` batch by batch as the workers deliver them, until done or cancelled.
    fn write_all(
        &mut self,
        total: usize,
        prepared: mpsc::Receiver<PreparedBatch>,
        held: &AtomicU64,
        progress: &mut impl FnMut(Progress),
    ) -> Result<(), ImportError> {
        let mut done = 0;
        while done < total {
            if self.cancel.load(Ordering::Relaxed) {
                self.report.cancelled = true;
                break;
            }
            // The workers only stop early when cancelled.
            let Ok(results) = prepared.recv() else {
                self.report.cancelled = true;
                break;
            };
            done += results.len();
            let bytes: u64 = results.iter().map(FileEntries::held_bytes).sum();
            self.write_batch(results)?;
            held.fetch_sub(bytes, Ordering::Relaxed);
            if self.report.cancelled {
                break;
            }
            progress(Progress { done: done.min(total), total });
        }
        Ok(())
    }

    /// Writes (or, in a dry run, checks) one batch and adds it to the report.
    fn write_batch(&mut self, results: PreparedBatch) -> Result<(), ImportError> {
        let batch = self.plan(results);
        let outcomes = if self.dry_run { self.check_all(&batch)? } else { self.insert_all(&batch)? };
        // Only the files written: a cancel can stop partway through a batch.
        for p in &batch[..outcomes.len()] {
            self.add_warnings(p);
        }
        for (p, outcome) in batch.iter().zip(outcomes) {
            match outcome {
                Ok(id) => self.add_imported(p, id),
                Err(e) => self.add_skipped(p, e),
            }
        }
        Ok(())
    }

    /// The files to write, placed under the target with unique titles. Files that can't
    /// be imported go to the report.
    fn plan(&mut self, results: PreparedBatch) -> Vec<Prepared> {
        let mut batch = Vec::with_capacity(results.len());
        for file in results {
            // An archive is one file on disk and as many as it holds in the report.
            self.report.files += file.files().saturating_sub(1);
            self.report.ignored += file.ignored;
            if file.page_assets > 0 {
                *self.unsupported.entry(PAGE_ASSETS.into()).or_default() += file.page_assets;
            }
            for Entry { rel, result } in file.entries {
                match result {
                    Ok(mut p) => {
                        // After `prepare`, so the default topic stays the source-relative top folder.
                        p.folder = target_folder(&self.target, &p.folder);
                        give_unique_title(&mut p, &mut self.planned);
                        batch.push(p);
                    }
                    Err(PrepareError::Unsupported) => {
                        let ext = formats::extension(&rel);
                        let format = if ext.is_empty() { "no extension".to_string() } else { format!(".{ext}") };
                        *self.unsupported.entry(format).or_default() += 1;
                    }
                    // By detected format, not one line per file: an archive holds thousands.
                    Err(PrepareError::UnsupportedDocument(kind)) => *self.unsupported.entry(kind).or_default() += 1,
                    Err(e) => self.skipped.push(
                        false,
                        FileMessage { path: rel.to_string_lossy().replace('\\', "/"), message: e.to_string() },
                    ),
                }
            }
        }
        batch
    }

    /// Dry run: whether each note would be written, without writing anything.
    fn check_all(&self, batch: &[Prepared]) -> Result<Vec<db::Result<i64>>, ImportError> {
        Ok(on_vault(self.session, self.vault_path, |v| {
            let mut outcomes = Vec::with_capacity(batch.len());
            for p in batch {
                let taken = v.note_exists(&p.folder, &p.title)?;
                outcomes.push(if taken { Err(db::Error::TitleTaken) } else { Ok(0) });
            }
            Ok(outcomes)
        })?)
    }

    /// Writes the notes in transactions of at most [`INSERT_BUDGET`], with a pause
    /// between them. Stops early when cancelled.
    fn insert_all(&mut self, batch: &[Prepared]) -> Result<Vec<db::Result<i64>>, ImportError> {
        let notes: Vec<NewNote> = batch
            .iter()
            .map(|p| NewNote {
                folder: &p.folder,
                title: &p.title,
                body: &p.body,
                created_at: p.created_at,
                updated_at: p.updated_at,
            })
            .collect();
        let mut outcomes = Vec::with_capacity(notes.len());
        while outcomes.len() < notes.len() {
            if !outcomes.is_empty() {
                std::thread::sleep(WRITE_PAUSE);
                if self.cancel.load(Ordering::Relaxed) {
                    self.report.cancelled = true;
                    break;
                }
            }
            let rest = &notes[outcomes.len()..];
            outcomes.extend(on_vault(self.session, self.vault_path, |v| v.import_notes_within(rest, INSERT_BUDGET))?);
        }
        Ok(outcomes)
    }

    fn add_warnings(&mut self, p: &Prepared) {
        for w in &p.warnings {
            self.report.warning_count += 1;
            if self.report.warnings.len() < MAX_REPORTED {
                self.report.warnings.push(FileMessage { path: p.path.clone(), message: w.clone() });
            }
        }
    }

    fn add_imported(&mut self, p: &Prepared, id: i64) {
        self.report.imported += 1;
        *self.folders.entry(p.folder.clone()).or_default() += 1;
        self.imported_ids.push(id);
        if self.dry_run && self.report.samples.len() < SAMPLE_COUNT && p.body != p.original {
            self.report.samples.push(Sample {
                path: p.path.clone(),
                folder: p.folder.clone(),
                before: truncate(&p.original),
                after: truncate(&p.body),
            });
        }
    }

    fn add_skipped(&mut self, p: &Prepared, e: db::Error) {
        let exists = matches!(e, db::Error::TitleTaken);
        let message = if exists {
            self.report.already_exist += 1;
            let folder = if p.folder.is_empty() { "the vault root".to_string() } else { format!("'{}'", p.folder) };
            format!("a note titled '{}' already exists in {folder}", p.title)
        } else {
            e.to_string()
        };
        self.skipped.push(exists, FileMessage { path: p.path.clone(), message });
    }

    /// The report, and the ids of the notes written.
    fn finish(self) -> (ImportReport, Vec<i64>) {
        let mut report = self.report;
        let mut unsupported: Vec<FormatCount> =
            self.unsupported.into_iter().map(|(format, count)| FormatCount { format, count }).collect();
        unsupported.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.format.cmp(&b.format)));
        report.unsupported = unsupported;
        report.skipped_count = self.skipped.count;
        report.skipped = self.skipped.into_list();
        report.folder_count = self.folders.len();
        report.folders = largest_folders(self.folders);
        (report, self.imported_ids)
    }
}

/// The skipped files listed in the report: up to [`MAX_REPORTED`] that couldn't be read,
/// then as many that already exist as fit, numbered so they go back into source order.
#[derive(Default)]
struct Skipped {
    count: usize,
    failed: Vec<(usize, FileMessage)>,
    exist: Vec<(usize, FileMessage)>,
}

impl Skipped {
    fn push(&mut self, exists: bool, message: FileMessage) {
        let list = if exists { &mut self.exist } else { &mut self.failed };
        if list.len() < MAX_REPORTED {
            list.push((self.count, message));
        }
        self.count += 1;
    }

    fn into_list(mut self) -> Vec<FileMessage> {
        self.exist.truncate(MAX_REPORTED - self.failed.len());
        let mut all = self.failed;
        all.append(&mut self.exist);
        all.sort_unstable_by_key(|(n, _)| *n);
        all.into_iter().map(|(_, m)| m).collect()
    }
}

/// The [`MAX_REPORTED`] folders with the most notes (ties by name), sorted by name.
fn largest_folders(folders: BTreeMap<String, usize>) -> Vec<FolderCount> {
    let mut all: Vec<FolderCount> = folders.into_iter().map(|(folder, count)| FolderCount { folder, count }).collect();
    if all.len() > MAX_REPORTED {
        // Stable, so equal counts keep name order.
        all.sort_by(|a, b| b.count.cmp(&a.count));
        all.truncate(MAX_REPORTED);
        all.sort_by(|a, b| a.folder.cmp(&b.folder));
    }
    all
}

/// [`prepare_entries`] on `threads` threads, in file order: all of `files`, or the
/// first of them when their text reached [`MAX_HELD_BYTES`] in `held`. `None` when
/// `stopped` said so first.
fn prepare_batch(
    source: &Path,
    files: &[PathBuf],
    rules: &[CompiledRule],
    threads: usize,
    stopped: &(dyn Fn() -> bool + Sync),
    held: &AtomicU64,
) -> Option<PreparedBatch> {
    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, FileEntries)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads.min(files.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    // Checked before a file is taken, so every file taken is finished
                    // and the batch is the first so many files without a gap.
                    while !stopped() && held.load(Ordering::Relaxed) < MAX_HELD_BYTES {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= files.len() {
                            break;
                        }
                        let entries = prepare_entries(source, &files[i], rules);
                        held.fetch_add(entries.held_bytes(), Ordering::Relaxed);
                        done.push((i, entries));
                    }
                    done
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    if results.len() < files.len() && stopped() {
        return None;
    }
    results.sort_unstable_by_key(|(i, _)| *i);
    Some(results.into_iter().map(|(_, r)| r).collect())
}

/// Files with the same name in one folder (`letter.txt`, `letter.rtf`) would get the
/// same title; later ones get their extension added (`letter (rtf)`). Clashes with
/// notes already in the vault are left alone: those files are skipped, so importing
/// a folder again only adds what is new.
fn give_unique_title(p: &mut Prepared, planned: &mut HashSet<(String, String)>) {
    let folder = p.folder.to_lowercase();
    if planned.insert((folder.clone(), p.title.to_lowercase())) {
        return;
    }
    // The extension is the file's own (`html#003fs=2&d=1`), so it can hold characters
    // a title can't.
    let base = if p.extension.is_empty() {
        p.title.clone()
    } else {
        replace_title_chars(&format!("{} ({})", p.title, decode_hash_escapes(&p.extension)))
    };
    let mut title = base.clone();
    let mut n = 2;
    while !planned.insert((folder.clone(), title.to_lowercase())) {
        title = format!("{base} {n}");
        n += 1;
    }
    p.warnings.push(format!("renamed to '{title}': another file in this folder has the same name"));
    p.title = title;
}

/// Runs `f` on the open vault if it is still the one the import started in, so a vault
/// unlocked after a lock mid-import is never written to.
fn on_vault<T>(
    session: &Session,
    vault_path: &Path,
    f: impl FnOnce(&mut db::Vault) -> db::Result<T>,
) -> Result<T, SessionError> {
    if session.path().as_deref() != Some(vault_path) {
        return Err(SessionError::Locked);
    }
    session.with_vault(f)
}

fn truncate(s: &str) -> String {
    if s.len() <= SAMPLE_MAX_BYTES {
        return s.to_string();
    }
    let mut end = SAMPLE_MAX_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(n: usize) -> FileMessage {
        FileMessage { path: format!("f{n:05}"), message: String::new() }
    }

    fn prepared(folder: &str, title: &str) -> Prepared {
        Prepared {
            path: format!("{folder}/{title}.md"),
            folder: folder.into(),
            title: title.into(),
            body: format!("changed {title}"),
            created_at: 0,
            created_from: CreatedFrom::Modified,
            updated_at: 0,
            warnings: Vec::new(),
            original: title.into(),
            extension: "md".into(),
        }
    }

    fn with_writer<T>(dry_run: bool, f: impl FnOnce(&mut Writer) -> T) -> T {
        let session = Session::default();
        let cancel = AtomicBool::new(false);
        f(&mut Writer::new(&session, Path::new("v"), "t".into(), dry_run, &cancel))
    }

    #[test]
    fn plan_counts_unsupported_files_and_reports_unreadable_ones() {
        let files: Vec<PathBuf> = ["a.md", "b.png", "c", "d.md", "e.doc", "f.doc"].iter().map(PathBuf::from).collect();
        let results = vec![
            Ok(prepared("x", "a")),
            Err(PrepareError::Unsupported),
            Err(PrepareError::Unsupported),
            Err(PrepareError::TooLarge(11 * 1_048_576)),
            Err(PrepareError::UnsupportedDocument("Word document".into())),
            Err(PrepareError::UnsupportedDocument("Word document".into())),
        ];
        // The last file is an archive: three files in it for one file on disk.
        let one = |entry| FileEntries { entries: vec![entry], ignored: 0, page_assets: 0 };
        let mut results: PreparedBatch =
            files.into_iter().zip(results).map(|(rel, result)| one(Entry { rel, result })).collect();
        results.push(FileEntries { ignored: 1, page_assets: 1, ..one(Entry { rel: "g/note.md".into(), result: Ok(prepared("g", "note")) }) });
        with_writer(false, |w| {
            let batch = w.plan(results);
            assert_eq!(batch.len(), 2);
            assert_eq!((w.report.files, w.report.ignored), (2, 1), "the two entries beyond the archive itself");
            assert_eq!(w.unsupported.get(PAGE_ASSETS), Some(&1));
            assert_eq!(batch[0].folder, "t/x");
            assert_eq!(w.unsupported.get(".png"), Some(&1));
            assert_eq!(w.unsupported.get("Word document"), Some(&2));
            assert_eq!(w.unsupported.get("no extension"), Some(&1));
            assert_eq!(w.skipped.count, 1);
            assert_eq!(std::mem::take(&mut w.skipped).into_list()[0].path, "d.md");
        });
    }

    #[test]
    fn warnings_are_counted_and_listed_up_to_the_cap() {
        with_writer(false, |w| {
            let mut p = prepared("", "a");
            p.warnings = vec!["one".into(), "two".into()];
            w.add_warnings(&p);
            assert_eq!(w.report.warning_count, 2);
            assert_eq!(w.report.warnings.len(), 2);
            w.report.warnings = (0..MAX_REPORTED).map(message).collect();
            w.add_warnings(&p);
            assert_eq!(w.report.warning_count, 4);
            assert_eq!(w.report.warnings.len(), MAX_REPORTED);
        });
    }

    #[test]
    fn only_a_dry_run_samples_changed_files() {
        let mut unchanged = prepared("", "same");
        unchanged.body = unchanged.original.clone();
        with_writer(true, |w| {
            w.add_imported(&prepared("f", "a"), 0);
            w.add_imported(&unchanged, 0);
            assert_eq!((w.report.imported, w.report.samples.len(), w.imported_ids.len()), (2, 1, 2));
            assert_eq!(w.folders.get("f"), Some(&1));
        });
        with_writer(false, |w| {
            w.add_imported(&prepared("f", "a"), 7);
            assert!(w.report.samples.is_empty());
            assert_eq!(w.imported_ids, [7]);
        });
    }

    #[test]
    fn a_skipped_note_says_why() {
        with_writer(false, |w| {
            w.add_skipped(&prepared("", "root"), db::Error::TitleTaken);
            w.add_skipped(&prepared("f", "in folder"), db::Error::TitleTaken);
            w.add_skipped(&prepared("f", "bad"), db::Error::InvalidTitle("bad".into()));
            assert_eq!(w.report.already_exist, 2);
            assert_eq!(w.skipped.count, 3);
            let messages: Vec<String> = std::mem::take(&mut w.skipped).into_list().into_iter().map(|m| m.message).collect();
            assert!(messages.contains(&"a note titled 'root' already exists in the vault root".to_string()));
            assert!(messages.contains(&"a note titled 'in folder' already exists in 'f'".to_string()));
            assert!(messages.contains(&"invalid title: bad".to_string()));
        });
    }

    #[test]
    fn a_lost_worker_counts_as_cancelled() {
        let (ready, prepared) = mpsc::sync_channel::<PreparedBatch>(1);
        drop(ready);
        with_writer(false, |w| {
            w.write_all(1, prepared, &AtomicU64::new(0), &mut |_| {}).unwrap();
            assert!(w.report.cancelled);
        });
    }

    #[test]
    fn cancelling_before_the_first_batch_writes_nothing() {
        let session = Session::default();
        let cancel = AtomicBool::new(true);
        let mut w = Writer::new(&session, Path::new("v"), String::new(), false, &cancel);
        let (_ready, prepared) = mpsc::sync_channel::<PreparedBatch>(1);
        w.write_all(1, prepared, &AtomicU64::new(0), &mut |_| panic!("no progress")).unwrap();
        assert!(w.report.cancelled);
    }

    #[test]
    fn a_batch_ends_when_its_text_reaches_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = ["a.md", "b.md", "c.md"].iter().map(PathBuf::from).collect();
        for file in &files {
            fs::write(dir.path().join(file), "Some text.").unwrap();
        }
        let batch = |held: u64, threads: usize| {
            let held = AtomicU64::new(held);
            let batch = prepare_batch(dir.path(), &files, &[], threads, &|| false, &held).unwrap();
            (batch.len(), held.into_inner())
        };
        let (len, held) = batch(0, 4);
        assert_eq!(len, 3);
        assert!(held >= 3 * 2 * "Some text.".len() as u64, "the text before and after cleaning: {held}");
        // One byte under the limit: the first file reaches it, and the rest waits.
        assert_eq!(batch(MAX_HELD_BYTES - 1, 1).0, 1);
        assert!(prepare_batch(dir.path(), &files, &[], 2, &|| true, &AtomicU64::new(0)).is_none(), "stopped");
    }

    /// A name that is not UTF-8 (old Latin-1 archives on Linux) keeps its bytes, so
    /// the folder and the file can be opened.
    #[cfg(unix)]
    #[test]
    fn names_that_are_not_utf8_are_scanned_and_read() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(OsStr::from_bytes(b"caf\xE9"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(OsStr::from_bytes(b"men\xFA.md")), "Coffee.").unwrap();
        fs::write(dir.path().join(".hidden"), "Not this.").unwrap();
        let scan = scan(dir.path()).unwrap();
        assert_eq!(scan.files.len(), 1);
        let prepared = prepare(dir.path(), &scan.files[0], &[]).unwrap();
        assert!(prepared.body.contains("Coffee."), "{}", prepared.body);
    }

    #[test]
    fn text_is_converted_per_format() {
        let mut warnings = Vec::new();
        assert_eq!(to_text(Format::Markdown, "# a", &mut warnings), ("# a".to_string(), Route::Markdown));
        assert_eq!(to_text(Format::Rtf, r"{\rtf1 Hello}", &mut warnings).0.trim(), "Hello");
        assert!(warnings.is_empty());
        assert!(to_text(Format::Html, "<p>Hi <b>there</b></p>", &mut warnings).0.contains("**there**"));
        assert_eq!(to_text(Format::Rtf, "plain, not rtf", &mut warnings), ("plain, not rtf".to_string(), Route::Text));
        assert_eq!(warnings, ["not a valid RTF document; imported as text"]);
    }

    #[test]
    fn found_fields_go_into_the_frontmatter() {
        let found = rules::RuleOutput {
            author: Some("Ann".into()),
            author_email: Some("ann@example.com".into()),
            tags: vec!["b".into(), "c".into()],
            attributes: vec![("status".into(), vec!["done".into()])],
            created_at: Some(0),
            ..Default::default()
        };
        let (body, parsed) = with_found_fields("---\ntags: [a, b]\n---\n", "text", &found, "Work/Sub");
        assert_eq!(parsed.frontmatter_tags, ["a", "b"]);
        assert!(body.ends_with("text"));
        for expected in ["author: Ann", "topic: Work", "status: done", "created: 1970-01-01"] {
            assert!(body.contains(expected), "{expected} missing from {body}");
        }
        assert_eq!(markdown::parse(&body).frontmatter_tags, ["a", "b", "c"]);
        // The topic comes from the rules, or from the note itself, before the folder.
        let (body, _) = with_found_fields("", "text", &rules::RuleOutput { topic: Some("T".into()), ..Default::default() }, "Work");
        assert!(body.contains("topic: T"));
        let (body, _) = with_found_fields("---\ntopic: Own\n---\n", "text", &Default::default(), "Work");
        assert!(body.contains("topic: Own") && !body.contains("Work"));
    }

    #[test]
    fn the_created_date_falls_back_in_order() {
        let found = |ms| rules::RuleOutput { created_at: ms, ..Default::default() };
        let parsed = |body: &str| markdown::parse(body);
        let dated = parsed("---\ncreated: 2020-05-06\n---\nx");
        let plain = parsed("x");
        let (ms, from) = created_date(&found(Some(7)), &dated, "2019-01-02 note", Some(8), 9);
        assert_eq!((ms, from), (7, CreatedFrom::Rule));
        let (ms, from) = created_date(&found(None), &dated, "2019-01-02 note", Some(8), 9);
        assert_eq!((Some(ms), from), (dated.created_at, CreatedFrom::Frontmatter));
        let (ms, from) = created_date(&found(None), &plain, "2019-01-02 note", Some(8), 9);
        assert_eq!((Some(ms), from), (dates::date_in_name("2019-01-02 note"), CreatedFrom::FileName));
        assert_eq!(created_date(&found(None), &plain, "note", Some(8), 9), (8, CreatedFrom::Document));
        assert_eq!(created_date(&found(None), &plain, "note", None, 9), (9, CreatedFrom::Modified));
    }
    #[test]
    fn skipped_files_are_capped_with_unreadable_ones_kept_first() {
        let mut skipped = Skipped::default();
        for n in 0..10_000 {
            // Every 100th file couldn't be read; the rest already exist.
            skipped.push(n % 100 != 0, message(n));
        }
        assert_eq!(skipped.count, 10_000);
        let list = skipped.into_list();
        assert_eq!(list.len(), MAX_REPORTED);
        let failed: Vec<&str> = list.iter().map(|m| m.path.as_str()).filter(|p| p.ends_with("00")).collect();
        assert_eq!(failed.len(), 100, "every unreadable file is listed");
        assert_eq!(failed.last(), Some(&"f09900"));
        assert!(list.windows(2).all(|w| w[0].path < w[1].path), "source order");
    }

    #[test]
    fn only_the_largest_folders_are_listed_sorted_by_name() {
        let folders: BTreeMap<String, usize> =
            (0..MAX_REPORTED + 500).map(|n| (format!("d{n:05}"), if n % 2 == 0 { 2 } else { 1 })).collect();
        let listed = largest_folders(folders);
        assert_eq!(listed.len(), MAX_REPORTED);
        // All 1,250 two-note folders, then the one-note folders that come first by name.
        assert_eq!(listed.iter().filter(|f| f.count == 2).count(), (MAX_REPORTED + 500) / 2);
        assert!(listed.iter().any(|f| f.folder == "d00001"));
        assert!(!listed.iter().any(|f| f.folder == "d02499"));
        assert!(listed.windows(2).all(|w| w[0].folder < w[1].folder));
    }

    /// The titles `give_unique_title` gives files in one folder, in order, each with
    /// whether it got the "renamed" warning. Every title must pass `validate_title`.
    fn unique_titles(files: &[(&str, &str)]) -> Vec<(String, bool)> {
        let mut planned = HashSet::new();
        files
            .iter()
            .map(|(title, extension)| {
                let mut p = prepared("x", title);
                p.extension = (*extension).into();
                give_unique_title(&mut p, &mut planned);
                assert!(crate::db::validate_title(&p.title).is_ok(), "{:?} fails validate_title", p.title);
                let renamed = p.warnings.iter().any(|w| w.starts_with(&format!("renamed to '{}'", p.title)));
                (p.title, renamed)
            })
            .collect()
    }

    fn titles_only(files: &[(&str, &str)]) -> Vec<String> {
        unique_titles(files).into_iter().map(|(t, _)| t).collect()
    }

    #[test]
    fn a_clashing_query_string_name_gets_its_question_mark_back() {
        // `index.html#003Fs=2&d=1` next to `index.html`; extensions come lowercased.
        let titles = unique_titles(&[("index", "html"), ("index", "html#003fs=2&d=1")]);
        assert_eq!(titles, [("index".to_string(), false), ("index (html?s=2&d=1)".to_string(), true)]);
    }

    #[test]
    fn a_clashing_name_with_brackets_in_its_extension_gets_a_valid_title() {
        let titles = titles_only(&[("notes", "txt"), ("notes", "t[1]")]);
        assert_eq!(titles, ["notes", "notes (t(1))"]);
    }

    #[test]
    fn a_hash_without_four_hex_digits_is_replaced_not_decoded() {
        assert_eq!(titles_only(&[("a", "md"), ("a", "html#top")]), ["a", "a (html top)"]);
        assert_eq!(titles_only(&[("a", "md"), ("a", "html#03f")]), ["a", "a (html 03f)"], "three digits");
        assert_eq!(titles_only(&[("a", "md"), ("a", "html#")]), ["a", "a (html )"]);
        assert_eq!(titles_only(&[("a", "md"), ("a", "x#0009y")]), ["a", "a (x 0009y)"], "a tab isn't decoded");
        assert_eq!(titles_only(&[("a", "md"), ("a", "x#005Dy")]), ["a", "a (x)y)"], "decoded, then replaced");
    }

    #[test]
    fn a_hash_before_a_multibyte_character_does_not_panic() {
        assert_eq!(titles_only(&[("a", "md"), ("a", "x#ééé")]), ["a", "a (x ééé)"]);
        assert_eq!(titles_only(&[("a", "md"), ("a", "#00")]), ["a", "a ( 00)"]);
    }

    #[test]
    fn three_or_more_clashing_files_get_numbered_valid_titles() {
        let titles = titles_only(&[
            ("index", "html"),
            ("index", "html#003fs=2"),
            ("index", "html#003fs=2"),
            ("index", "html#003fs=2"),
            ("notes", "t[1]"),
            ("notes", "t[1]"),
            ("notes", "t]1["),
        ]);
        assert_eq!(
            titles,
            ["index", "index (html?s=2)", "index (html?s=2) 2", "index (html?s=2) 3", "notes", "notes (t(1))", "notes (t)1()"]
        );
    }

    #[test]
    fn a_document_reader_that_fails_on_text_gives_way_to_raw_text() {
        // Starts like a zip, so the start is not taken for text; the zip reader fails.
        let text = [b"PK\x03\x04".as_slice(), &b"notes after a short binary header\n".repeat(10)].concat();
        let prepare = |name: &str| prepare_from(Path::new(name), &[], &mut std::io::Cursor::new(&text), text.len() as u64, 0, &[]);
        let note = prepare("letter.docx").unwrap();
        assert!(note.body.contains("imported_as: raw-text"), "{}", note.body);
        assert!(note.warnings[0].starts_with("imported as raw text: reading the .docx file failed: damaged or not a zip file"));
        assert_eq!(note.title, "letter");
        // A PDF cut off after its first lines is PDF source, not a note.
        let pdf = b"%PDF-1.4 is the start of a PDF file, and these are notes about that.\n".repeat(10);
        let cut = prepare_from(Path::new("cut.pdf"), &[], &mut std::io::Cursor::new(&pdf), pdf.len() as u64, 0, &[]);
        assert!(cut.unwrap_err().to_string().starts_with("damaged or not a readable PDF"));
    }

    #[test]
    fn raw_text_is_only_tried_on_files_that_could_not_be_parsed() {
        let rel = Path::new("a.zip");
        let text = b"plain text".to_vec();
        assert!(raw_text(rel, text.clone(), &Failure::Refused("password-protected".into())).is_none());
        assert!(raw_text(rel, text, &Failure::Damaged("damaged or not a zip file (x)".into())).is_some());
    }
}
