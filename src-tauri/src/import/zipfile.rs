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

/// A zip read from a file or from bytes in memory (`Cursor`).
pub struct Archive<R> {
    zip: ZipArchive<R>,
}

impl<R: Read + Seek> Archive<R> {
    pub fn open(reader: R) -> Result<Self, Error> {
        Ok(Self { zip: ZipArchive::new(reader)? })
    }

    pub fn has(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }

    /// The whole of one entry, refused when it unpacks to more than `limit` bytes
    /// whatever its directory entry claims.
    pub fn read(&mut self, name: &str, limit: u64) -> Result<Vec<u8>, Error> {
        let index = self.zip.index_for_name(name).ok_or_else(|| Error::Missing(name.to_string()))?;
        let file = self.zip.by_index(index)?;
        if file.size() > limit {
            return Err(Error::TooLarge { name: name.to_string(), limit });
        }
        let mut out = Vec::with_capacity(file.size() as usize);
        // One byte over the limit shows that the stated size was a lie.
        file.take(limit + 1).read_to_end(&mut out).map_err(|e| Error::Damaged(e.to_string()))?;
        if out.len() as u64 > limit {
            return Err(Error::TooLarge { name: name.to_string(), limit });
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
    fn parts_are_found_and_read() {
        let bytes = zip_of(&[("a.txt", b"alpha"), ("dir/", b""), ("dir/b.txt", b"beta")]);
        let mut zip = open(&bytes).unwrap();
        assert!(zip.has("dir/b.txt") && !zip.has("c.txt"));
        assert_eq!(zip.read("a.txt", 100).unwrap(), b"alpha");
        assert_eq!(zip.read("dir/b.txt", 100).unwrap(), b"beta");
        assert_eq!(zip.read("c.txt", 100), Err(Error::Missing("c.txt".into())));
        assert_eq!(zip.read_optional("c.txt", 100), Ok(None));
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
                let _ = zip.read("a.txt", 1000);
                let _ = zip.read("b.txt", 1000);
            }
        }
        // Flipped bytes in the data: an error or other bytes, never a panic.
        for i in (0..bytes.len()).step_by(3) {
            let mut bad = bytes.clone();
            bad[i] ^= 0xFF;
            if let Ok(mut zip) = open(&bad) {
                let _ = zip.read("a.txt", 1000);
                let _ = zip.read("b.txt", 1000);
            }
        }
    }
}
