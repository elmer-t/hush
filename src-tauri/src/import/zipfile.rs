//! Reading zip files: the container of `.docx`, `.odt` and `.epub`, and
//! of ordinary archives. The one place the `zip` crate is used. Nothing is written to
//! disk, and every read is capped, because a few kilobytes of zip can unpack to gigabytes.

use std::io::{Read, Seek};

use zip::ZipArchive;
use zip::result::ZipError;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Error {
    #[error("damaged or not a zip file ({0})")]
    Damaged(String),
    #[error("password-protected")]
    Encrypted,
    #[error("'{name}' unpacks to more than {} MB", limit >> 20)]
    TooLarge { name: String, limit: u64 },
    #[error("'{0}' is missing")]
    Missing(String),
}

impl From<ZipError> for Error {
    fn from(e: ZipError) -> Self {
        match e {
            ZipError::InvalidPassword => Self::Encrypted,
            ZipError::UnsupportedArchive(reason) if reason.to_lowercase().contains("password") => Self::Encrypted,
            ZipError::FileNotFound => Self::Missing(String::new()),
            e => Self::Damaged(e.to_string()),
        }
    }
}

impl From<Error> for super::document::Failure {
    /// Only [`Error::Damaged`] says the file may not be a zip at all.
    fn from(e: Error) -> Self {
        match e {
            Error::Damaged(_) => Self::Damaged(e.to_string()),
            e => Self::Refused(e.to_string()),
        }
    }
}

/// What the directory of a zip says about one entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub index: usize,
    /// As stored, with `/` separators.
    pub name: String,
    pub is_dir: bool,
    /// Uncompressed size according to the directory. Not trusted: reads are capped.
    pub size: u64,
    pub compressed_size: u64,
    pub encrypted: bool,
    /// Last modified, in ms since the epoch (the stored local time read as UTC).
    pub modified: Option<i64>,
}

/// 1980-01-02 00:00 UTC: an entry dated before it carries no time.
const NO_TIME_BEFORE_MS: i64 = 315_619_200_000;

/// A zip read from a file or from bytes in memory (`Cursor`).
pub struct Archive<R> {
    zip: ZipArchive<R>,
}

impl<R: Read + Seek> Archive<R> {
    pub fn open(reader: R) -> Result<Self, Error> {
        Ok(Self { zip: ZipArchive::new(reader)? })
    }

    pub fn len(&self) -> usize {
        self.zip.len()
    }

    /// The reader the archive was opened on, as the archive left it.
    pub fn into_inner(self) -> R {
        self.zip.into_inner()
    }

    pub fn has(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }

    /// The directory entry at `index`, without reading the file; `None` past the end
    /// or when its name cannot be decoded.
    pub fn entry(&self, index: usize) -> Option<Entry> {
        let file = self.zip.by_index_data(index).ok()?;
        // Windows tools write `\` between folders, against the format's rules.
        let name = file.name().ok()?.replace('\\', "/");
        let modified = file.last_modified().and_then(|d| {
            chrono::NaiveDate::from_ymd_opt(d.year().into(), d.month().into(), d.day().into())?
                .and_hms_opt(d.hour().into(), d.minute().into(), d.second().into())
                .map(|t| t.and_utc().timestamp_millis())
        });
        Some(Entry {
            index,
            name,
            is_dir: file.is_dir(),
            size: file.size(),
            compressed_size: file.compressed_size(),
            encrypted: file.encrypted(),
            // 1980-01-01 is what a tool writes that stores no time.
            modified: modified.filter(|ms| *ms >= NO_TIME_BEFORE_MS),
        })
    }

    /// The whole of one entry, refused when it unpacks to more than `limit` bytes
    /// whatever its directory entry claims.
    pub fn read(&mut self, name: &str, limit: u64) -> Result<Vec<u8>, Error> {
        let index = self.zip.index_for_name(name).ok_or_else(|| Error::Missing(name.to_string()))?;
        self.read_index(index, limit)
    }

    pub fn read_index(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, Error> {
        let file = self.zip.by_index(index)?;
        let name = file.name().map(|n| n.into_owned()).unwrap_or_default();
        if file.size() > limit {
            return Err(Error::TooLarge { name, limit });
        }
        let mut out = Vec::with_capacity(file.size() as usize);
        // One byte over the limit shows that the stated size was a lie.
        file.take(limit + 1).read_to_end(&mut out).map_err(|e| Error::Damaged(e.to_string()))?;
        if out.len() as u64 > limit {
            return Err(Error::TooLarge { name, limit });
        }
        Ok(out)
    }

    /// [`read`](Self::read) for a part that may be absent: `None` when it is.
    pub fn read_optional(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, Error> {
        match self.read(name, limit) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(Error::Missing(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Whether an entry name stays inside the archive when used as a path: not absolute,
/// no `..` step, and no step that starts like a drive (`C:`), which on Windows would
/// replace the path it is joined to. Any other `:` is part of a file name
/// (`Re: offer.txt`).
pub fn is_safe_name(name: &str) -> bool {
    let drive = |step: &str| matches!(step.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    !name.is_empty() && !name.starts_with('/') && !name.contains('\0') && name.split('/').all(|step| step != ".." && !drive(step))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// An archive over bytes in memory.
    pub(crate) fn open(bytes: &[u8]) -> Result<Archive<Cursor<&[u8]>>, Error> {
        Archive::open(Cursor::new(bytes))
    }

    use zip::write::SimpleFileOptions;

    /// A zip of `(name, content)` entries, deflated.
    pub(crate) fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, SimpleFileOptions::default()).unwrap();
            } else {
                writer.start_file(*name, SimpleFileOptions::default()).unwrap();
                writer.write_all(content).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn entries_are_listed_and_read() {
        let bytes = zip_of(&[("a.txt", b"alpha"), ("dir/", b""), ("dir/b.txt", b"beta")]);
        let mut zip = open(&bytes).unwrap();
        assert_eq!(zip.len(), 3);
        assert!(zip.has("dir/b.txt") && !zip.has("c.txt"));
        let entries: Vec<Entry> = (0..zip.len()).filter_map(|i| zip.entry(i)).collect();
        assert_eq!(entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt", "dir/", "dir/b.txt"]);
        assert!(entries[1].is_dir && !entries[0].is_dir && !entries[0].encrypted);
        assert_eq!(entries[2].size, 4);
        assert!(entries[0].modified.is_none(), "written without a time, which the format stores as 1980-01-01");
        assert_eq!(zip.read("a.txt", 100).unwrap(), b"alpha");
        assert_eq!(zip.read_index(2, 100).unwrap(), b"beta");
        assert_eq!(zip.read("c.txt", 100), Err(Error::Missing("c.txt".into())));
        assert_eq!(zip.read_optional("c.txt", 100), Ok(None));
        assert!(zip.entry(3).is_none());
    }

    #[test]
    fn reads_are_capped_whatever_the_directory_says() {
        let big = vec![b'a'; 200_000];
        let mut bytes = zip_of(&[("big.txt", &big)]);
        assert!(bytes.len() < 2_000, "200 kB of one letter packs to almost nothing");
        let limit = 100_000;
        let too_large = Err(Error::TooLarge { name: "big.txt".into(), limit });
        assert_eq!(open(&bytes).unwrap().read("big.txt", limit), too_large);
        // The same archive claiming a small size: every 200,000 (40 0D 03 00) becomes 10.
        let size = 200_000u32.to_le_bytes();
        let mut patched = 0;
        for i in 0..bytes.len() - 4 {
            if bytes[i..i + 4] == size {
                bytes[i..i + 4].copy_from_slice(&10u32.to_le_bytes());
                patched += 1;
            }
        }
        assert!(patched >= 2, "local header and directory");
        let read = open(&bytes).and_then(|mut z| z.read("big.txt", limit));
        assert!(read.is_err(), "a lying size is caught: {read:?}");
    }

    #[test]
    fn damaged_archives_are_errors_not_panics() {
        assert!(matches!(open(b"PK\x03\x04 nothing more").err(), Some(Error::Damaged(_))));
        assert!(open(b"").is_err());
        let bytes = zip_of(&[("a.txt", b"alpha alpha alpha alpha"), ("b.txt", b"beta")]);
        for end in 0..bytes.len() {
            if let Ok(mut zip) = open(&bytes[..end]) {
                for i in 0..zip.len() {
                    let _ = zip.entry(i);
                    let _ = zip.read_index(i, 1000);
                }
            }
        }
        // Flipped bytes in the data: an error or other bytes, never a panic.
        for i in (0..bytes.len()).step_by(3) {
            let mut bad = bytes.clone();
            bad[i] ^= 0xFF;
            if let Ok(mut zip) = open(&bad) {
                for i in 0..zip.len() {
                    let _ = zip.read_index(i, 1000);
                }
            }
        }
    }

    #[test]
    fn unsafe_entry_names_are_recognised() {
        for ok in ["a.txt", "dir/b.txt", "a..b/c", "..a/b", "Re: offer.txt", "log/12:30 notes.md", "ab:c"] {
            assert!(is_safe_name(ok), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "C:/x", "c:x", "a/C:x", "a/..", "a\0b"] {
            assert!(!is_safe_name(bad), "{bad}");
        }
    }
}
