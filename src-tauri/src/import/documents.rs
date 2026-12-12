//! Document formats that are not text but hold text: which reader a file goes to, by
//! its content. A format gets its reader here when its issue lands; until then the file
//! is counted under the format [`formats::document_kind`] names.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::document::Document;
use super::zipfile::Archive;
use super::{docx, formats, odt};

/// A source file larger than this is not read into memory to look inside it.
pub const MAX_SOURCE_BYTES: u64 = 100 * 1024 * 1024;

/// Converts the document in `file` when a reader knows its format. `head` is the start
/// of the file, already read; `len` its size. `None` when no reader does: the file is
/// then counted as unsupported. `Err` is the reason a document could not be read.
pub fn convert<R: Read + Seek>(path: &Path, head: &[u8], file: &mut R, len: u64) -> Option<Result<Document, String>> {
    let ext = formats::extension(path);
    if head.starts_with(formats::ZIP_MAGIC) {
        let mut zip = match Archive::open(&mut *file) {
            Ok(zip) => zip,
            // Only a file that claims to be a document is reported as a damaged one.
            Err(e) => return formats::is_zipped_document(&ext).then(|| Err(e.to_string())),
        };
        return if docx::is_docx(&mut zip) {
            Some(docx::convert(&mut zip).and_then(with_text))
        } else if odt::is_odt(&mut zip) {
            Some(odt::convert(&mut zip).and_then(with_text))
        } else {
            None
        };
    }
    // Word encrypts a .docx with a password by wrapping it in an OLE file.
    if head.starts_with(formats::OLE_MAGIC) && formats::is_zipped_document(&ext) {
        return match is_encrypted_package(file, len) {
            Ok(true) => Some(Err("password-protected".into())),
            Ok(false) => None,
            Err(e) => Some(Err(e)),
        };
    }
    None
}

/// A document without any text (pictures only) is not worth an empty note.
fn with_text(document: Document) -> Result<Document, String> {
    if document.markdown.trim().is_empty() { Err("no text in the document".into()) } else { Ok(document) }
}

/// Whether an OLE file holds an `EncryptedPackage` stream: an encrypted Office document.
fn is_encrypted_package<R: Read + Seek>(file: &mut R, len: u64) -> Result<bool, String> {
    if len > MAX_SOURCE_BYTES {
        return Err(source_too_large(len));
    }
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut bytes)).map_err(|e| format!("could not be read: {e}"))?;
    // Stream names are stored as UTF-16.
    let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
    Ok(bytes.windows(name.len()).any(|w| w == name))
}

pub fn source_too_large(len: u64) -> String {
    format!(
        "source file too large to read ({:.0} MB; documents up to {} MB are read)",
        len as f64 / 1_048_576.0,
        MAX_SOURCE_BYTES >> 20
    )
}
