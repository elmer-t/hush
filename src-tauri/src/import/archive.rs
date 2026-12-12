//! Archives: a `.zip` is imported as a folder named after it, in its place, and a
//! `.gz` as the one file it holds. The entries go through the same importer as files
//! on disk. Nothing is unpacked to disk: an entry is read into memory, converted and
//! dropped, and every read is capped.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use super::documents::MAX_SOURCE_BYTES;
use super::rules::CompiledRule;
use super::zipfile::{self, Archive};
use super::{Entry, PrepareError, Tree, docx, formats, odt, prepare_from, scan_tree};

/// Entries (files and folders) one archive may hold.
pub const MAX_ENTRIES: usize = 10_000;
/// Bytes one archive may unpack to, archives inside it included.
pub const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
/// How many times its own size an archive may unpack to …
const MAX_RATIO: u64 = 200;
/// … once it unpacks to more than this: small files of one repeated line pack very well.
const RATIO_FLOOR_BYTES: u64 = 16 * 1024 * 1024;
/// An archive in an archive is read; an archive in that one is not.
const MAX_DEPTH: usize = 2;

/// Where an archive is read from, and what is left of its allowance.
pub struct Context<'a> {
    pub rules: &'a [CompiledRule],
    /// The archive's modified time, for entries that carry none.
    pub modified: i64,
    /// 1 for an archive on disk.
    pub depth: usize,
    /// Bytes that may still be unpacked.
    pub budget: u64,
}

impl<'a> Context<'a> {
    pub fn new(rules: &'a [CompiledRule], modified: i64) -> Self {
        Self { rules, modified, depth: 1, budget: MAX_UNPACKED_BYTES }
    }
}

fn failed(rel: &Path, reason: impl Into<String>) -> Vec<Entry> {
    vec![Entry { rel: rel.to_path_buf(), result: Err(PrepareError::Unreadable(reason.into())) }]
}

/// The notes of a zip at `rel`: one entry per file in it, under a folder named after
/// the archive, or one entry for the archive when it cannot be read or holds nothing
/// to import. A zip that is a Word or OpenDocument file is that document.
pub fn expand_zip<R: Read + Seek>(rel: &Path, reader: R, len: u64, context: &mut Context) -> Vec<Entry> {
    let mut zip = match Archive::open(reader) {
        Ok(zip) => zip,
        Err(e) => return failed(rel, e.to_string()),
    };
    if docx::is_docx(&mut zip) || odt::is_odt(&mut zip) {
        let mut reader = zip.into_inner();
        let result = match reader.seek(SeekFrom::Start(0)) {
            Ok(_) => prepare_from(rel, &mut reader, len, context.modified, context.rules),
            Err(e) => Err(e.into()),
        };
        return vec![Entry { rel: rel.to_path_buf(), result }];
    }
    if zip.len() > MAX_ENTRIES {
        return failed(rel, format!("{} entries in the archive; up to {MAX_ENTRIES} are read", zip.len()));
    }
    let entries: Vec<zipfile::Entry> = (0..zip.len()).filter_map(|i| zip.entry(i)).filter(|e| !e.is_dir).collect();
    if entries.iter().any(|e| e.encrypted) {
        return failed(rel, "password-protected");
    }
    if let Some(entry) = entries.iter().find(|e| !zipfile::is_safe_name(&e.name)) {
        let name: String = entry.name.chars().take(60).collect();
        return failed(rel, format!("an entry with an unsafe path ('{name}')"));
    }
    let unpacked: u64 = entries.iter().map(|e| e.size).fold(0, u64::saturating_add);
    if unpacked > MAX_UNPACKED_BYTES {
        return failed(rel, too_large());
    }
    if unpacked > RATIO_FLOOR_BYTES && unpacked / len.max(1) > MAX_RATIO {
        return failed(rel, format!("unpacks to {} times its size; up to {MAX_RATIO} times is read", unpacked / len.max(1)));
    }

    let tree = ZipTree::new(&entries);
    let Ok(scan) = scan_tree(&tree) else { return failed(rel, "damaged or not a zip file (its folders could not be listed)") };
    let folder = rel.with_extension("");
    let mut out = Vec::new();
    let count = |error: fn() -> PrepareError, n: usize, out: &mut Vec<Entry>| {
        out.extend((0..n).map(|_| Entry { rel: rel.to_path_buf(), result: Err(error()) }));
    };
    count(|| PrepareError::Ignored, scan.ignored, &mut out);
    count(|| PrepareError::PageAsset, scan.page_assets, &mut out);
    for file in &scan.files {
        let inner = folder.join(file);
        let Some(entry) = tree.entry(file) else { continue };
        let bytes = match zip.read_index(entry.index, MAX_SOURCE_BYTES.min(context.budget)) {
            Ok(bytes) => bytes,
            // The allowance ran out: the sizes in the directory were not the real ones.
            Err(zipfile::Error::TooLarge { .. }) if context.budget < MAX_SOURCE_BYTES => return failed(rel, too_large()),
            Err(e) => {
                out.push(Entry { rel: inner, result: Err(PrepareError::Unreadable(e.to_string())) });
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
        return failed(rel, format!("nothing to import among its {} files{}", entries.len(), reason.unwrap_or_default()));
    }
    out
}

/// The note of a `.gz` at `rel`: the one file it holds, named as the archive without
/// its `.gz`.
pub fn expand_gz<R: Read>(rel: &Path, reader: R, context: &mut Context) -> Vec<Entry> {
    let limit = MAX_SOURCE_BYTES.min(context.budget);
    let mut bytes = Vec::new();
    if let Err(e) = flate2::read::GzDecoder::new(reader).take(limit + 1).read_to_end(&mut bytes) {
        return failed(rel, format!("damaged or not a gzip file ({e})"));
    }
    if bytes.len() as u64 > limit {
        return failed(rel, too_large());
    }
    context.budget -= bytes.len() as u64;
    let modified = context.modified;
    expand_bytes(&rel.with_extension(""), bytes, modified, context)
}

/// One file out of an archive, last changed at `modified`: an archive itself, or a
/// file like any on disk.
fn expand_bytes(rel: &Path, bytes: Vec<u8>, modified: i64, context: &mut Context) -> Vec<Entry> {
    let kind = formats::extension(rel);
    let len = bytes.len() as u64;
    if kind != "zip" && kind != "gz" {
        let result = prepare_from(rel, &mut Cursor::new(bytes), len, modified, context.rules);
        return vec![Entry { rel: rel.to_path_buf(), result }];
    }
    if context.depth >= MAX_DEPTH {
        return failed(rel, "an archive inside an archive inside an archive; two levels are read");
    }
    let outer = std::mem::replace(&mut context.modified, modified);
    context.depth += 1;
    let entries = match kind.as_str() {
        "zip" => expand_zip(rel, Cursor::new(bytes), len, context),
        _ => expand_gz(rel, Cursor::new(bytes), context),
    };
    context.depth -= 1;
    context.modified = outer;
    entries
}

fn too_large() -> String {
    format!("unpacks to more than {} MB", MAX_UNPACKED_BYTES >> 20)
}

/// The files of a zip as a folder tree, for the same walk as a folder on disk.
struct ZipTree<'a> {
    /// Per folder (`""` for the top), its files and folders by name.
    folders: BTreeMap<String, BTreeMap<String, Option<&'a zipfile::Entry>>>,
}

impl<'a> ZipTree<'a> {
    fn new(entries: &'a [zipfile::Entry]) -> Self {
        let mut folders: BTreeMap<String, BTreeMap<String, Option<&zipfile::Entry>>> = BTreeMap::new();
        for entry in entries {
            let steps: Vec<&str> = entry.name.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
            let Some((file, dirs)) = steps.split_last() else { continue };
            let mut parent = String::new();
            for dir in dirs {
                // A folder wins over a file of the same name.
                folders.entry(parent.clone()).or_default().insert(dir.to_string(), None);
                if !parent.is_empty() {
                    parent.push('/');
                }
                parent.push_str(dir);
            }
            folders.entry(parent).or_default().entry(file.to_string()).or_insert(Some(entry));
        }
        Self { folders }
    }

    fn entry(&self, file: &Path) -> Option<&'a zipfile::Entry> {
        let name = file.file_name()?.to_string_lossy();
        let parent = file.parent().map(key).unwrap_or_default();
        self.folders.get(&parent)?.get(name.as_ref()).copied().flatten()
    }
}

/// A relative path with `/` between its steps, as the tree keys folders.
fn key(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

impl Tree for ZipTree<'_> {
    fn list(&self, dir: &Path) -> std::io::Result<Vec<(String, bool)>> {
        Ok(self.folders.get(&key(dir)).map(|f| f.iter().map(|(name, entry)| (name.clone(), entry.is_none())).collect()).unwrap_or_default())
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
        assert_eq!(
            listed(&zip("old/archive.zip", &bytes)),
            [
                "old/archive.zip: !system or code file",
                "old/archive.zip: !web page asset",
                "old/archive.zip: !web page asset",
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
        // And one inside an archive, under its own name.
        let outer = zip_of(&[("docs/ferry.docx", &docx)]);
        assert_eq!(listed(&zip("outer.zip", &outer)), ["outer/docs/ferry.docx: ferry in outer/docs"]);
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
        assert_eq!(reason(&zip_of(&[("a.png", b"\x89PNG"), ("b.exe", b"MZ")])), "a.zip: !nothing to import among its 2 files");
        assert_eq!(reason(&zip_of(&[])), "a.zip: !nothing to import among its 0 files");
        assert!(reason(b"PK\x03\x04 and nothing else").starts_with("a.zip: !damaged or not a zip file"));
        let many: Vec<(String, &[u8])> = (0..=MAX_ENTRIES).map(|i| (format!("{i}.txt"), &b"x"[..])).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        assert_eq!(reason(&zip_of(&many)), "a.zip: !10001 entries in the archive; up to 10000 are read");
    }

    #[test]
    fn the_allowance_is_for_the_whole_archive() {
        let bytes = zip_of(&[("a.txt", &[b'a'; 600]), ("b.txt", &[b'b'; 600])]);
        let mut context = Context::new(&[], 0);
        context.budget = 1000;
        let entries = expand_zip(Path::new("a.zip"), Cursor::new(&bytes), bytes.len() as u64, &mut context);
        assert_eq!(listed(&entries), ["a.zip: !unpacks to more than 256 MB"]);
    }

    #[test]
    fn a_gz_is_the_file_inside_it() {
        use std::io::Write;
        let gz = |content: &[u8]| {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(content).unwrap();
            encoder.finish().unwrap()
        };
        let expand = |rel: &str, bytes: &[u8]| listed(&expand_gz(Path::new(rel), bytes, &mut Context::new(&[], 0)));
        assert_eq!(expand("logs/notes.txt.gz", &gz(b"Some notes.")), ["logs/notes.txt: notes in logs"]);
        assert_eq!(expand("backup.tar.gz", &gz(b"a tar")), ["backup.tar: !format not supported yet"]);
        assert_eq!(expand("inner.zip.gz", &gz(&zip_of(&[("a.txt", b"alpha")]))), ["inner/a.txt: a in inner"]);
        let damaged = expand("cut.txt.gz", &gz(b"Some notes, long enough to cut.")[..20]);
        assert!(damaged[0].starts_with("cut.txt.gz: !damaged or not a gzip file"), "{damaged:?}");
        assert!(expand("not.gz", b"plain text")[0].starts_with("not.gz: !damaged or not a gzip file"));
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
}
