//! Document formats that are not text but hold text: which reader a file goes to, by
//! its content. A format gets its reader here when its issue lands; until then the file
//! is counted under the format [`formats::document_kind`] names.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::document::Document;
use super::zipfile::Archive;
use super::{doc, docx, formats, odt, pdf};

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
    if head.starts_with(formats::OLE_MAGIC) {
        return ole(&ext, file, len);
    }
    if head.starts_with(formats::PDF_MAGIC) {
        // The signature is long enough to believe behind any extension.
        return Some(whole(file, len).and_then(pdf::convert).and_then(with_text));
    }
    None
}

/// The whole file in memory, for a reader that wants it so.
fn whole<R: Read + Seek>(file: &mut R, len: u64) -> Result<Vec<u8>, String> {
    if len > MAX_SOURCE_BYTES {
        return Err(source_too_large(len));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut bytes)).map_err(|e| format!("could not be read: {e}"))?;
    Ok(bytes)
}

/// An OLE file: a Word document, an encrypted `.docx`, or something else (a sheet, a
/// Works file) that no reader here knows.
fn ole<R: Read + Seek>(ext: &str, file: &mut R, len: u64) -> Option<Result<Document, String>> {
    let claims_word = formats::is_word_binary(ext) || formats::is_zipped_document(ext);
    if len > MAX_SOURCE_BYTES {
        // Only a file that claims to be a document is reported; others are counted.
        return claims_word.then(|| Err(source_too_large(len)));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    if let Err(e) = file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut bytes)) {
        return Some(Err(format!("could not be read: {e}")));
    }
    if doc::has_stream(&bytes, "WordDocument") {
        match doc::convert(bytes) {
            Ok(document) => Some(with_text(document)),
            // The stream name was that of a Word file embedded in another program's
            // file (a Works file, a message): not a Word file, so not a damaged one.
            Err(doc::Failure::Unreadable(_)) if !claims_word => None,
            Err(failure) => Some(Err(failure.reason())),
        }
    } else if doc::has_stream(&bytes, "EncryptedPackage") {
        // Word encrypts a .docx with a password by wrapping it in an OLE file. Excel
        // and PowerPoint do the same, so only a Word name is believed.
        claims_word.then(|| Err("password-protected".into()))
    } else {
        // Behind a Word extension this is a Word file that lost its directory, or
        // another program's file with the wrong name. Elsewhere it is not ours.
        formats::is_word_binary(ext)
            .then(|| Err(doc::Failure::Unreadable("no text stream".into()).reason()))
    }
}

/// A document without any text (pictures only) is not worth an empty note.
fn with_text(document: Document) -> Result<Document, String> {
    if document.markdown.trim().is_empty() { Err("no text in the document".into()) } else { Ok(document) }
}

pub fn source_too_large(len: u64) -> String {
    format!(
        "source file too large to read ({:.0} MB; documents up to {} MB are read)",
        len as f64 / 1_048_576.0,
        MAX_SOURCE_BYTES >> 20
    )
}
