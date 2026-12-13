//! Document formats that are not text but hold text: which reader a file goes to, by
//! its content. A format gets its reader here when its issue lands; until then the file
//! is counted under the format [`formats::document_kind`] names.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::document::{Document, Failure};
use super::zipfile::Archive;
use super::{Route, doc, docx, formats, odt, pdf, salvage};

/// A source file larger than this is not read into memory to look inside it.
pub const MAX_SOURCE_BYTES: u64 = 100 * 1024 * 1024;

/// Converts the document in `file` when a reader knows its format. `head` is the start
/// of the file, already read; `len` its size. `None` when no reader does: the file is
/// then counted as unsupported. `Err` is why a document could not be read. With the
/// document comes the route that read it.
pub fn convert<R: Read + Seek>(path: &Path, head: &[u8], file: &mut R, len: u64) -> Option<Result<(Route, Document), Failure>> {
    let ext = formats::extension(path);
    if head.starts_with(formats::LIT_MAGIC) {
        // Compressed, with a scheme of its own: nothing to salvage.
        return Some(Err(Failure::Refused(
            "Microsoft Reader book (.lit), which Hush cannot read: convert it to EPUB outside Hush and import that".into(),
        )));
    }
    if head.starts_with(formats::ZIP_MAGIC) {
        let mut zip = match Archive::open(&mut *file) {
            Ok(zip) => zip,
            // Only a file that claims to be a document is reported as a damaged one.
            Err(e) => return formats::is_zipped_document(&ext).then(|| Err(e.into())),
        };
        return if docx::is_docx(&mut zip) {
            Some(docx::convert(&mut zip).map_err(Failure::Damaged).and_then(with_text).map(|d| (Route::Docx, d)))
        } else if odt::is_odt(&mut zip) {
            Some(odt::convert(&mut zip).map_err(Failure::Damaged).and_then(with_text).map(|d| (Route::Odt, d)))
        } else {
            None
        };
    }
    if head.starts_with(formats::OLE_MAGIC) {
        return ole(&ext, file, len);
    }
    if head.starts_with(formats::PDF_MAGIC) {
        // The same signature names a "PDF document" behind any extension since #274.
        return Some(whole(file, len).and_then(pdf::convert).map(|d| (Route::Pdf, d)));
    }
    // A document format without a reader: what text it holds in the open.
    let kind = salvage::kind(&ext, head)?;
    Some(whole(file, len).and_then(|bytes| salvage_text(kind, &ext, &bytes)).map(|d| (Route::Salvage(kind), d)))
}

/// Salvaging is the last thing tried on a format without a reader: when it finds
/// nothing, that is the answer.
fn salvage_text(kind: salvage::Kind, ext: &str, bytes: &[u8]) -> Result<Document, Failure> {
    salvage::convert(kind, ext, bytes).map_err(Failure::Refused)
}

/// The whole file in memory, for a reader that wants it so.
fn whole<R: Read + Seek>(file: &mut R, len: u64) -> Result<Vec<u8>, Failure> {
    if len > MAX_SOURCE_BYTES {
        return Err(Failure::Refused(source_too_large(len)));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut bytes))
        .map_err(|e| Failure::Refused(format!("could not be read: {e}")))?;
    Ok(bytes)
}

/// An OLE file: a Word document, an encrypted `.docx`, or something else (a sheet, a
/// Works file) that no reader here knows.
fn ole<R: Read + Seek>(ext: &str, file: &mut R, len: u64) -> Option<Result<(Route, Document), Failure>> {
    let claims_word = formats::is_word_binary(ext) || formats::is_zipped_document(ext);
    if len > MAX_SOURCE_BYTES && !claims_word && salvage::kind(ext, formats::OLE_MAGIC).is_none() {
        // Only a file that claims to be a document is reported; others are counted.
        return None;
    }
    let bytes = match whole(file, len) {
        Ok(bytes) => bytes,
        Err(reason) => return Some(Err(reason)),
    };
    if doc::has_stream(&bytes, "WordDocument") {
        let route = if doc::is_word_6(&bytes) { Route::Word6 } else { Route::Word };
        match doc::convert(bytes) {
            Ok(document) => Some(with_text(document).map(|d| (route, d))),
            Err(doc::Failure::Encrypted) => Some(Err(Failure::Refused(doc::Failure::Encrypted.reason()))),
            // A Word file older or stranger than the reader takes, or a Word file
            // embedded in another program's file (a Works file, a message), which is
            // not a damaged Word file.
            // The reader took the bytes: they are read again.
            Err(failure) => match whole(file, len) {
                Ok(bytes) => unread_ole(ext, &bytes, claims_word.then(|| Failure::Damaged(failure.reason()))),
                Err(reason) => Some(Err(reason)),
            },
        }
    } else if doc::has_stream(&bytes, "EncryptedPackage") {
        // Word encrypts a .docx with a password by wrapping it in an OLE file. Excel
        // and PowerPoint do the same, so only a Word name is believed.
        claims_word.then(|| Err(Failure::Refused("password-protected".into())))
    } else {
        // Behind a Word extension this is a Word file that lost its directory, or
        // another program's file with the wrong name. Elsewhere it is not ours.
        let reason =
            formats::is_word_binary(ext).then(|| Failure::Damaged(doc::Failure::Unreadable("no text stream".into()).reason()));
        unread_ole(ext, &bytes, reason)
    }
}

/// Streams that say an OLE file is a spreadsheet, a presentation or a mail message:
/// not a text document, whatever its name.
const OTHER_PROGRAMS_STREAMS: &[&str] = &["Workbook", "PowerPoint Document", "__substg1.0_"];

/// An OLE file that no reader takes: its text when it has a document's extension and
/// text can be salvaged. Else `word_reason`, why the Word reader refused a file that
/// claims to be Word's; else why nothing was salvaged; `None` for a file that is no
/// document (a sheet, a message), which is counted.
fn unread_ole(ext: &str, bytes: &[u8], word_reason: Option<Failure>) -> Option<Result<(Route, Document), Failure>> {
    let salvaged = salvage::kind(ext, formats::OLE_MAGIC)
        .filter(|_| !OTHER_PROGRAMS_STREAMS.iter().any(|name| doc::has_stream(bytes, name)))
        .map(|kind| salvage_text(kind, ext, bytes).map(|d| (Route::Salvage(kind), d)));
    match (salvaged, word_reason) {
        (Some(Ok(document)), _) => Some(Ok(document)),
        (_, Some(reason)) => Some(Err(reason)),
        (salvaged, None) => salvaged,
    }
}

/// A document without any text (pictures only) is not worth an empty note.
fn with_text(document: Document) -> Result<Document, Failure> {
    if document.markdown.trim().is_empty() { Err(Failure::Refused("no text in the document".into())) } else { Ok(document) }
}

pub fn source_too_large(len: u64) -> String {
    format!(
        "source file too large to read ({:.0} MB; documents up to {} MB are read)",
        len as f64 / 1_048_576.0,
        MAX_SOURCE_BYTES >> 20
    )
}
