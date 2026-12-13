//! Word `.doc` files (Word 6 to 2003): OLE files with the text in a `WordDocument`
//! stream. Read by the `office_oxide` crate, chosen on a spike (see docs/decisions.md);
//! this module turns its document model into the importer's blocks.
//!
//! Kept: paragraphs, headings, bold and italic, lists (as bullets), tables, links,
//! footnotes, endnotes and comments at the end, text boxes. Dropped: images, field
//! codes, hidden text, and headers and footers where the reader tells them apart.

use std::io::Cursor;

use office_oxide::ir::{Element, InlineContent, List, Note};
use office_oxide::options::ParseOptions;
use office_oxide::{Document as WordDocument, DocumentFormat, OfficeError};

use super::document::{self, Block, Document, Span, parse_document_date};

/// Lists and tables nested deeper than this are not followed.
const MAX_NESTING: usize = 16;

/// Characters of text the reader may produce for one file. A note holds 10 MB at
/// most, so more than this is never kept; the reader's own default is 256 Mi.
const MAX_TEXT_CHARS: usize = 16 << 20;

/// Memory the reader may spend on what a small file can multiply (pictures, padding).
const MAX_READER_MEMORY: u64 = 128 << 20;

/// Table cells kept for one file, the empty ones that pad a merged cell included.
const MAX_TABLE_CELLS: usize = 200_000;

/// The reader runs each parse on a thread of its own and reports a panic there as
/// an error. A release build aborts on a panic before that happens, so the tests
/// look for this text: no damaged file may produce it.
pub const PANIC_MARK: &str = "reader panicked";

/// Whether an OLE file holds the stream with this name. Stream names are stored as
/// UTF-16 in the file's directory, wherever that sits, so the whole file is searched:
/// a file that embeds another one matches on the embedded file's streams too.
pub fn has_stream(ole: &[u8], name: &str) -> bool {
    let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    ole.windows(name.len()).any(|w| w == name)
}

/// Why a Word binary file gave no document.
#[derive(Debug, PartialEq)]
pub enum Failure {
    Encrypted,
    Unreadable(String),
}

impl Failure {
    pub fn reason(self) -> String {
        match self {
            Failure::Encrypted => "password-protected".into(),
            Failure::Unreadable(why) => format!("damaged or not a readable Word file ({why})"),
        }
    }
}

/// Whether the Word file `ole` is in the format of Word 6 and Word 95, which the
/// reader reads another way than Word 97 and later: the first two bytes of its text
/// stream say so. The reader opens the file the same way, so a file that would stop
/// this stops the reader too.
pub fn is_word_6(ole: &[u8]) -> bool {
    let Ok(mut container) = office_oxide::cfb::CfbReader::new(Cursor::new(ole)) else { return false };
    let Ok(stream) = container.open_stream("WordDocument") else { return false };
    // Word 6 and 95 for Windows, and the three of Word 6 for the Macintosh.
    matches!(stream.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]])), Some(0xA5DC | 0xA697..=0xA699))
}

/// Converts a Word binary file. The reader wants to own the bytes.
pub fn convert(bytes: Vec<u8>) -> Result<Document, Failure> {
    let mut options = ParseOptions::default();
    options.limits.text_chars = MAX_TEXT_CHARS;
    options.limits.memory_bytes = MAX_READER_MEMORY;
    let word =
        WordDocument::from_reader_with(Cursor::new(bytes), DocumentFormat::Doc, &options).map_err(|e| match e {
            OfficeError::Doc(office_oxide::doc::DocError::Encrypted) => Failure::Encrypted,
            OfficeError::Panic(what) => Failure::Unreadable(format!("{PANIC_MARK}: {what}")),
            e => Failure::Unreadable(e.to_string()),
        })?;
    let ir = word.to_ir();
    let mut out = Output::default();
    for section in &ir.sections {
        // The section's headers and footers are left where they are.
        out.elements(&section.elements, 0);
    }
    let mut warnings = Vec::new();
    if ir.metadata.text_truncated || !ir.metadata.warnings.is_empty() {
        // The reader's own lines name file structures; one plain sentence is enough.
        warnings.push("parts of the file could not be read; text or pictures may be missing".to_string());
    }
    if out.cells > MAX_TABLE_CELLS {
        warnings.push(format!("tables beyond {MAX_TABLE_CELLS} cells were left out"));
    }
    let created_at = ir.metadata.created.as_deref().and_then(parse_document_date);
    Ok(Document { markdown: document::render(&out.finish()), created_at, warnings, ..Default::default() })
}

#[derive(Default)]
struct Output {
    blocks: Vec<Block>,
    footnotes: Vec<String>,
    endnotes: Vec<String>,
    comments: Vec<String>,
    cells: usize,
}

impl Output {
    fn elements(&mut self, elements: &[Element], nesting: usize) {
        if nesting > MAX_NESTING {
            return;
        }
        for element in elements {
            match element {
                Element::Heading(h) => self.blocks.push(Block::Heading(h.level.clamp(1, 6), spans(&h.content))),
                Element::Paragraph(p) => self.blocks.push(Block::Paragraph(spans(&p.content))),
                Element::List(list) => self.list_items(list, 0),
                Element::Table(table) => {
                    let mut rows = Vec::new();
                    for row in &table.rows {
                        let mut cells = Vec::new();
                        for cell in &row.cells {
                            let width = cell.col_span.clamp(1, 64) as usize;
                            self.cells = self.cells.saturating_add(width);
                            if self.cells > MAX_TABLE_CELLS {
                                break;
                            }
                            cells.push(flat_text(&cell.content, nesting + 1));
                            // A merged cell: empty cells keep the ones after it in place.
                            cells.extend(std::iter::repeat_n(String::new(), width - 1));
                        }
                        rows.push(cells);
                    }
                    if self.cells <= MAX_TABLE_CELLS && rows.iter().any(|r| r.iter().any(|c| !c.is_empty())) {
                        self.blocks.push(Block::Table(rows));
                    }
                }
                Element::TextBox(text_box) => self.elements(&text_box.content, nesting + 1),
                Element::Footnote(note) => self.footnotes.extend(note_text(note, nesting)),
                // The reader hands comments over as endnotes, told apart by their marker.
                Element::Endnote(note) if note.marker.as_deref() == Some("comment") => {
                    let text = note_text(note, nesting);
                    let author = note.author.as_deref().map(clean).filter(|a| !a.trim().is_empty());
                    self.comments.extend(text.map(|text| match author {
                        Some(author) => format!("{}: {text}", document::escape(author.trim())),
                        None => text,
                    }));
                }
                Element::Endnote(note) => self.endnotes.extend(note_text(note, nesting)),
                Element::CodeBlock(code) => self.blocks.push(Block::Paragraph(vec![Span::plain(code.content.as_str())])),
                // Images, shapes, breaks, and whatever a later version of the reader adds.
                _ => {}
            }
        }
    }

    /// Every item as a bullet: the reader does not tell numbered lists from bulleted
    /// ones reliably, and a wrong number is worse than a bullet.
    fn list_items(&mut self, list: &List, level: usize) {
        if level > MAX_NESTING {
            return;
        }
        for item in &list.items {
            let text = flat_text(&item.content, level);
            if !text.is_empty() {
                self.blocks.push(Block::ListItem { depth: level, ordered: false, spans: vec![Span::raw(text)] });
            }
            if let Some(nested) = &item.nested {
                self.list_items(nested, level + 1);
            }
        }
    }

    /// The reader does not say where in the text a note is referred to, so a Markdown
    /// footnote would be a definition without a mark. Notes and comments become
    /// lists under a heading of their own at the end.
    fn finish(mut self) -> Vec<Block> {
        for (title, texts) in [("Footnotes", self.footnotes), ("Endnotes", self.endnotes), ("Comments", self.comments)]
        {
            if texts.is_empty() {
                continue;
            }
            self.blocks.push(Block::Paragraph(vec![Span { bold: true, ..Span::plain(title) }]));
            let items = texts.into_iter().map(|text| Block::ListItem { depth: 0, ordered: true, spans: vec![Span::raw(text)] });
            self.blocks.extend(items);
        }
        self.blocks
    }
}

fn note_text(note: &Note, nesting: usize) -> Option<String> {
    let text = flat_text(&note.content, nesting + 1);
    (!text.is_empty()).then_some(text)
}

fn spans(content: &[InlineContent]) -> Vec<Span> {
    content
        .iter()
        .filter_map(|inline| match inline {
            InlineContent::Text(t) => {
                Some(Span { text: clean(&t.text), bold: t.bold, italic: t.italic, link: t.hyperlink.clone(), raw: false })
            }
            InlineContent::LineBreak => Some(Span::plain("\n")),
            // Note marks (the reader gives none for .doc) and comment anchors.
            _ => None,
        })
        .collect()
}

/// Word's control characters that a reader may let through: none of them is text.
fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            '\n' => Some('\n'),
            '\u{1e}' => Some('-'), // non-breaking hyphen
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Elements as one line of inline Markdown: for table cells, list items and notes.
fn flat_text(content: &[Element], nesting: usize) -> String {
    let mut parts = Vec::new();
    collect_inline(content, &mut parts, nesting);
    parts.join(" ")
}

fn collect_inline(content: &[Element], parts: &mut Vec<String>, nesting: usize) {
    if nesting > MAX_NESTING {
        return;
    }
    for element in content {
        let text = match element {
            Element::Heading(h) => document::inline(&spans(&h.content)),
            Element::Paragraph(p) => document::inline(&spans(&p.content)),
            Element::List(list) => {
                for item in &list.items {
                    collect_inline(&item.content, parts, nesting + 1);
                }
                continue;
            }
            Element::Table(table) => {
                for cell in table.rows.iter().flat_map(|r| &r.cells) {
                    collect_inline(&cell.content, parts, nesting + 1);
                }
                continue;
            }
            Element::TextBox(text_box) => {
                collect_inline(&text_box.content, parts, nesting + 1);
                continue;
            }
            _ => continue,
        };
        if !text.is_empty() {
            parts.push(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_names_are_found_as_utf16() {
        let mut ole = vec![0u8; 100];
        ole.extend("WordDocument".encode_utf16().flat_map(u16::to_le_bytes));
        assert!(has_stream(&ole, "WordDocument"));
        assert!(!has_stream(&ole, "EncryptedPackage"));
        assert!(!has_stream(b"WordDocument", "WordDocument"), "not as plain bytes");
    }

    #[test]
    fn garbage_is_an_error() {
        let reason = convert(Vec::new()).unwrap_err().reason();
        assert!(reason.starts_with("damaged or not a readable Word file"), "{reason}");
        assert!(!reason.contains(PANIC_MARK), "{reason}");
        assert!(convert(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 and nothing else".to_vec()).is_err());
    }

    #[test]
    fn control_characters_are_not_text() {
        assert_eq!(clean("a\tb\u{1e}c\u{7}\u{13}d\ne"), "a b-cd\ne");
    }
}
