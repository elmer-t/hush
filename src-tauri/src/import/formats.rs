//! What kind of file an import candidate is, and how to turn its bytes into text.

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// How a readable file is converted into a note body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Markdown, possibly with frontmatter and HTML fragments.
    Markdown,
    /// Plain text; cleaned like Markdown.
    Text,
    /// A whole HTML document.
    Html,
    Rtf,
    /// Data, kept verbatim in a fenced code block with this language.
    Code(&'static str),
}

const MARKDOWN: &[&str] = &["md", "markdown", "mdown", "mkd", "mdwn"];
const TEXT: &[&str] = &["txt", "text", "nfo", "me", "1st", "asc"];
const HTML: &[&str] = &["html", "htm", "xhtml", "shtml"];
const CODE: &[(&str, &str)] = &[
    ("csv", "csv"),
    ("tsv", "tsv"),
    ("json", "json"),
    ("xml", "xml"),
    ("log", ""),
    ("sql", "sql"),
    ("tex", "latex"),
];

/// Stylesheets, scripts, source code and configuration: files that belong to a system or
/// a program, not notes. They are skipped without being opened and counted as one group.
const IGNORED: &[&str] = &[
    "css", "js", "ts", "py", "sh", "bat", "cmd", "ps1", "c", "h", "cpp", "cs", "java", "rb", "php", "rs", "go", "pl",
    "vbs", "bas", "ini", "cfg", "conf", "inf", "cnf", "toml", "yaml", "yml", "sty",
];

/// Media, fonts, programs, databases and other formats that are never text, so they
/// are not even opened.
const NEVER_OPENED: &[&str] = &[
    "pages", "xls", "xlsx", "xlsm", "ods", "numbers", "ppt", "pptx", "odp", "key", "png", "jpg", "jpeg", "gif", "bmp",
    "tif", "tiff", "webp", "heic", "ico", "svg", "psd", "mp3", "wav", "ogg", "flac", "m4a", "wma", "mp4", "mov", "avi",
    "mkv", "wmv", "webm", "rar", "7z", "tgz", "bz2", "tar", "exe", "dll", "msi", "iso",
    "db", "sqlite", "mdb", "accdb", "ttf", "otf", "woff", "woff2", "eot", "swf", "class", "jar", "pst", "msg",
];

/// Document formats. The extension says little: an old `.doc` is often RTF or plain
/// text. These files are opened and judged by their content.
const DOCUMENT: &[&str] =
    &["doc", "dot", "wbk", "wrd", "wps", "wpd", "wri", "pdf", "docx", "dotx", "docm", "odt", "ott"];

pub const PDF_MAGIC: &[u8] = b"%PDF";
pub const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
pub const OLE_MAGIC: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
pub const WORDPERFECT_MAGIC: &[u8] = b"\xFFWPC";
pub const WRITE_MAGIC: [&[u8]; 2] = [&[0x31, 0xBE, 0, 0], &[0x32, 0xBE, 0, 0]];
pub const WORD2_MAGIC: &[u8] = &[0xDB, 0xA5];

/// File signatures of binary formats that may hide behind a text extension.
const MAGIC: &[&[u8]] = &[
    PDF_MAGIC,
    ZIP_MAGIC, // docx, odt, epub, …
    OLE_MAGIC, // doc, xls, msg, …
    b"\x89PNG",
    b"\xFF\xD8\xFF", // JPEG
    b"GIF8",
    b"MZ", // executables
];

/// The signature of a Microsoft Reader book (`.lit`).
pub const LIT_MAGIC: &[u8] = b"ITOLITLS";

/// How many bytes are looked at to tell text from binary.
pub const SNIFF_BYTES: usize = 8192;

/// The lowercased extension, or `""`.
pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Whether the extension is one people write notes in: Markdown, text, HTML or RTF.
pub fn is_document(path: &Path) -> bool {
    let ext = extension(path);
    [MARKDOWN, TEXT, HTML, &["rtf"]].iter().any(|list| list.contains(&ext.as_str()))
}

/// Sniffs a file. `None` means it is not text (or not a format we can read yet).
pub fn detect(path: &Path) -> std::io::Result<Option<Format>> {
    if never_text(path) {
        return Ok(None);
    }
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    File::open(path)?.take(SNIFF_BYTES as u64).read_to_end(&mut head)?;
    Ok(sniff(path, &head))
}

/// Whether the extension is a format that is never text, so the file needn't be opened.
pub fn never_text(path: &Path) -> bool {
    NEVER_OPENED.contains(&extension(path).as_str())
}

/// Whether the extension is one of a document that is a zip inside (`.docx`, `.odt`).
pub fn is_zipped_document(ext: &str) -> bool {
    matches!(ext, "docx" | "dotx" | "docm" | "odt" | "ott")
}

/// Whether the extension is one of a Word binary file (`.doc` and its relatives).
pub fn is_word_binary(ext: &str) -> bool {
    matches!(ext, "doc" | "dot" | "wbk" | "wrd")
}

/// A file that is text to look at but needs a reader of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrapped {
    /// A mail or news message (`.eml`, `.nws`).
    Mail,
    /// A web page saved as one MIME file (`.mht`).
    WebArchive,
    /// DOS text with ANSI escape sequences.
    Ansi,
}

/// Whether a file [`sniff`] took for text is one of the [`Wrapped`] kinds. Mail and
/// web archives go by extension: a file without one that starts with mail headers
/// stays plain text. ANSI text goes by `.ans` or by an escape sequence at the start
/// of a file that would otherwise be read as plain text.
pub fn wrapped(path: &Path, head: &[u8], format: Format) -> Option<Wrapped> {
    match extension(path).as_str() {
        "eml" | "nws" => Some(Wrapped::Mail),
        "mht" | "mhtml" => Some(Wrapped::WebArchive),
        "ans" => Some(Wrapped::Ansi),
        _ if format == Format::Text && super::ansi::has_escape_sequence(head) => Some(Wrapped::Ansi),
        _ => None,
    }
}

/// Whether the extension is a system or code file: left out without being opened.
pub fn ignored(path: &Path) -> bool {
    IGNORED.contains(&extension(path).as_str())
}

/// The name of the document format behind a file [`sniff`] found not to be text, from
/// its signature and extension; `head` is the start of the file. `None` when it is not
/// a document format: such a file is counted by its extension.
pub fn document_kind(path: &Path, head: &[u8]) -> Option<String> {
    let ext = extension(path);
    let ext = ext.as_str();
    let document_ext = DOCUMENT.contains(&ext);
    let kind = if head.starts_with(PDF_MAGIC) {
        "PDF document"
    } else if head.starts_with(OLE_MAGIC) {
        // The container says "Office", not which program: the extension has to.
        match ext {
            e if is_word_binary(e) => "Word document",
            "wps" => "Works document",
            _ => "Office document",
        }
    } else if !document_ext {
        // The signatures below are too short to trust behind any other extension.
        return None;
    } else if head.starts_with(ZIP_MAGIC) {
        match ext {
            "docx" | "dotx" | "docm" => "Word document (.docx)",
            "odt" | "ott" => "OpenDocument text",
            _ => "zipped document",
        }
    } else if head.starts_with(WORDPERFECT_MAGIC) {
        "WordPerfect document"
    } else if WRITE_MAGIC.iter().any(|m| head.starts_with(m)) {
        "Windows Write or Word for DOS document"
    } else if head.starts_with(WORD2_MAGIC) {
        "Word 2 document"
    } else {
        return Some(format!("unrecognised .{ext} document"));
    };
    Some(kind.to_string())
}

/// [`detect`] on bytes already read: the start of the file (at least [`SNIFF_BYTES`]
/// of it when it is that long; more is ignored). `path` gives the extension.
pub fn sniff(path: &Path, bytes: &[u8]) -> Option<Format> {
    if never_text(path) {
        return None;
    }
    let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
    if !looks_like_text(head) {
        return None;
    }
    let ext = extension(path);
    // An empty file is an empty note, except behind a document extension: there it
    // is a document that lost its content.
    if head.is_empty() && DOCUMENT.contains(&ext.as_str()) {
        return None;
    }
    Some(match ext.as_str() {
        e if MARKDOWN.contains(&e) => Format::Markdown,
        e if HTML.contains(&e) => Format::Html,
        "rtf" => Format::Rtf,
        e => match CODE.iter().find(|(x, _)| *x == e) {
            Some((_, lang)) => Format::Code(lang),
            None if TEXT.contains(&e) => Format::Text,
            // Unknown or no extension: go by the content.
            None => sniff_content(head),
        },
    })
}

/// The format of a whole file a reader could not parse, when it is text after all:
/// `None` when it is not. Stricter than [`sniff`] in that every byte counts, not only
/// the start, because a damaged binary file can start with readable text. Looser in
/// that a binary signature does not count: the signature is what sent the file to the
/// reader that failed. The caller caps the size.
pub fn whole_text(bytes: &[u8]) -> Option<Format> {
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !utf16 && (bytes.is_empty() || bytes.contains(&0) || control_bytes(bytes) * 100 > bytes.len()) {
        return None;
    }
    Some(sniff_content(&bytes[..bytes.len().min(SNIFF_BYTES)]))
}

/// Control characters other than whitespace (and the odd form feed or escape).
fn control_bytes(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B)).count()
}

fn sniff_content(head: &[u8]) -> Format {
    let start = String::from_utf8_lossy(&head[..head.len().min(512)]).trim_start_matches('\u{feff}').trim_start().to_lowercase();
    if start.starts_with("{\\rtf") {
        Format::Rtf
    } else if start.starts_with("<!doctype html") || start.starts_with("<html") {
        Format::Html
    } else {
        Format::Text
    }
}

fn looks_like_text(head: &[u8]) -> bool {
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return true; // UTF-16 with a byte order mark
    }
    if MAGIC.iter().any(|m| head.starts_with(m)) || head.contains(&0) {
        return false;
    }
    // Control characters mean binary.
    control_bytes(head) * 100 <= head.len()
}

/// Decodes text: UTF-8 or UTF-16 (by byte order mark), otherwise Windows-1252, which
/// also covers Latin-1. Line endings become `\n`. Returns a warning for the fallback.
pub fn decode(bytes: Vec<u8>) -> (String, Option<String>) {
    let (text, warning) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (utf16(rest, u16::from_le_bytes), None)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (utf16(rest, u16::from_be_bytes), None)
    } else {
        match String::from_utf8(bytes) {
            Ok(s) => (s, None),
            Err(e) => (
                e.into_bytes().iter().map(|&b| cp1252(b)).collect(),
                Some("not valid UTF-8; read as Windows-1252".to_string()),
            ),
        }
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    (text.replace("\r\n", "\n").replace('\r', "\n"), warning)
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    let words = bytes.as_chunks::<2>().0.iter().map(|&c| word(c));
    char::decode_utf16(words).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// A Windows-1252 byte as a char. Bytes that 1252 leaves undefined map like Latin-1.
pub fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// Wraps text in a fence longer than any backtick run inside it.
pub fn fenced(text: &str, lang: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let text = text.trim_end_matches('\n');
    format!("{fence}{lang}\n{text}\n{fence}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding() {
        assert_eq!(decode(b"caf\xc3\xa9\r\nx".to_vec()), ("café\nx".into(), None));
        let (text, warning) = decode(b"\x93caf\xe9\x94".to_vec());
        assert_eq!(text, "“café”");
        assert!(warning.is_some());
        assert_eq!(decode(b"\xFF\xFEh\0i\0\r\0\n\0".to_vec()).0, "hi\n");
        assert_eq!(decode(b"\xFE\xFF\0h\0i".to_vec()).0, "hi");
        assert_eq!(decode(b"\xEF\xBB\xBFbom".to_vec()).0, "bom");
    }

    #[test]
    fn text_or_binary() {
        assert!(looks_like_text(b"plain\ttext\n"));
        assert!(looks_like_text(b"\xFF\xFEa\0"));
        assert!(!looks_like_text(b"%PDF-1.4\n"));
        assert!(!looks_like_text(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1rest"));
        assert!(!looks_like_text(b"abc\0def"));
        assert!(!looks_like_text(b"\x01\x02\x03\x04ab"));
    }

    #[test]
    fn whole_files_are_text_without_nul_and_with_few_control_bytes() {
        assert_eq!(whole_text(b"plain notes\r\n"), Some(Format::Text));
        assert_eq!(whole_text(b"<html><body>x</body></html>"), Some(Format::Html));
        assert_eq!(whole_text(b"{\\rtf1 x}"), Some(Format::Rtf));
        assert_eq!(whole_text(b"\x93caf\xe9\x94"), Some(Format::Text), "Windows-1252");
        assert_eq!(whole_text(b"\xFF\xFEh\0i\0"), Some(Format::Text), "UTF-16 holds NUL bytes");
        let signed = [b"%PDF-1.4 is how a PDF starts. ".as_slice(), &[b'x'; 200]].concat();
        assert_eq!(whole_text(&signed), Some(Format::Text), "signatures don't count");
        assert_eq!(whole_text(b""), None);
        assert_eq!(whole_text(b"abc\0def"), None);
        let mut late_binary = vec![b'a'; SNIFF_BYTES * 2];
        late_binary.extend([1u8; 200]);
        assert!(looks_like_text(&late_binary[..SNIFF_BYTES]));
        assert_eq!(whole_text(&late_binary), None, "binary after the first 8 KB");
        let mut one_percent = vec![b'a'; 99];
        one_percent.push(1);
        assert_eq!(whole_text(&one_percent), Some(Format::Text));
        one_percent.push(1);
        assert_eq!(whole_text(&one_percent), None);
    }

    #[test]
    fn content_sniffing() {
        assert_eq!(sniff_content(b"{\\rtf1\\ansi"), Format::Rtf);
        assert_eq!(sniff_content(b"\n  <!DOCTYPE HTML>"), Format::Html);
        assert_eq!(sniff_content(b"Dear Jan,"), Format::Text);
    }

    #[test]
    fn documents_are_judged_by_content_before_extension() {
        let doc = Path::new("old/letter.doc");
        assert_eq!(sniff(doc, b"{\\rtf1\\ansi Dear Jan}"), Some(Format::Rtf));
        assert_eq!(sniff(doc, b"Dear Jan,\r\nplain text"), Some(Format::Text));
        assert_eq!(sniff(doc, b"<html><body>x</body></html>"), Some(Format::Html));
        let ole = OLE_MAGIC;
        assert_eq!(sniff(doc, ole), None);
        assert_eq!(sniff(doc, &ole[..5]), None, "truncated");
        assert_eq!(sniff(doc, b""), None, "an empty document is not an empty note");
        assert_eq!(document_kind(doc, b"").as_deref(), Some("unrecognised .doc document"));
        assert_eq!(sniff(Path::new("empty.txt"), b""), Some(Format::Text));
        assert_eq!(document_kind(doc, ole).as_deref(), Some("Word document"));
        assert_eq!(document_kind(Path::new("a.wps"), ole).as_deref(), Some("Works document"));
        assert_eq!(document_kind(Path::new("a.bin"), ole).as_deref(), Some("Office document"));
        assert_eq!(document_kind(Path::new("a.wpd"), ole).as_deref(), Some("Office document"));
        assert_eq!(document_kind(doc, b"PK\x03\x04").as_deref(), Some("zipped document"));
        assert_eq!(document_kind(Path::new("a.dat"), b"\xDB\xA5\0\0"), None, "short signatures need a document extension");
        assert_eq!(document_kind(Path::new("a.dot"), b"\xDB\xA5\0\0").as_deref(), Some("Word 2 document"));
        assert_eq!(document_kind(Path::new("a.txt"), b"%PDF-1.4").as_deref(), Some("PDF document"));
        assert_eq!(document_kind(Path::new("a.docx"), b"PK\x03\x04").as_deref(), Some("Word document (.docx)"));
        assert_eq!(document_kind(Path::new("a.odt"), b"PK\x03\x04").as_deref(), Some("OpenDocument text"));
        assert_eq!(document_kind(Path::new("a.wpd"), b"\xFFWPC\0").as_deref(), Some("WordPerfect document"));
        assert_eq!(
            document_kind(Path::new("a.wri"), b"\x31\xBE\0\0\0\xAB").as_deref(),
            Some("Windows Write or Word for DOS document")
        );
        assert_eq!(document_kind(doc, b"\x01\x02\0garbage").as_deref(), Some("unrecognised .doc document"));
        // Not a document format: counted by extension.
        assert_eq!(document_kind(Path::new("a.zip2"), b"PK\x03\x04"), None);
        assert_eq!(document_kind(Path::new("a.dat"), b"\x01\x02\0"), None);
    }

    #[test]
    fn system_and_code_files_are_ignored_but_data_is_kept() {
        for name in ["site.css", "app.JS", "setup.ini", "x.yml", "book.sty", "run.bat"] {
            assert!(ignored(Path::new(name)), "{name}");
        }
        for (name, lang) in [("a.csv", "csv"), ("a.json", "json"), ("a.xml", "xml"), ("a.log", ""), ("a.tex", "latex"), ("a.sql", "sql")] {
            assert!(!ignored(Path::new(name)), "{name}");
            assert_eq!(sniff(Path::new(name), b"x"), Some(Format::Code(lang)));
        }
        assert!(!ignored(Path::new("notes.txt")) && !ignored(Path::new("README")));
        assert!(never_text(Path::new("a.png")) && !never_text(Path::new("a.doc")) && !never_text(Path::new("a.pdf")));
    }

    #[test]
    fn fences_outrun_backticks() {
        assert_eq!(fenced("a,b\n", "csv"), "```csv\na,b\n```\n");
        assert_eq!(fenced("x ```` y", ""), "`````\nx ```` y\n`````\n");
    }
}
