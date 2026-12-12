//! Word `.doc` files (Word 6 to 2003): OLE files with the text in a `WordDocument`
//! stream. Read by the `office_oxide` crate, chosen on a spike (see docs/decisions.md);
//! this module turns its document model into the importer's blocks.
//!
//! Kept: paragraphs, headings, bold and italic, lists (as bullets), tables, links,
//! footnotes and endnotes at the end, text boxes. Dropped: images, headers and footers,
//! field codes.

use std::io::Cursor;

use office_oxide::ir::{Element, InlineContent, List, Note};
use office_oxide::{Document as WordDocument, DocumentFormat, OfficeError};

use super::document::{self, Block, Document, Span, parse_document_date};

/// Lists and tables nested deeper than this are not followed.
const MAX_NESTING: usize = 16;

/// Whether an OLE file holds the stream with this name. Stream names are stored as
/// UTF-16 in the file's directory, wherever that sits, so the whole file is searched.
pub fn has_stream(ole: &[u8], name: &str) -> bool {
    let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    ole.windows(name.len()).any(|w| w == name)
}

/// Converts a Word binary file. The reader wants to own the bytes.
pub fn convert(bytes: Vec<u8>) -> Result<Document, String> {
    let word = WordDocument::from_reader(Cursor::new(bytes), DocumentFormat::Doc).map_err(|e| match e {
        OfficeError::Doc(office_oxide::doc::DocError::Encrypted) => "password-protected".to_string(),
        e => format!("damaged or not a readable Word file ({e})"),
    })?;
    let ir = word.to_ir();
    let mut blocks = Vec::new();
    let mut notes = Vec::new();
    for section in &ir.sections {
        // The section's headers and footers are left where they are.
        elements(&section.elements, &mut blocks, &mut notes, 0);
    }
    blocks.extend(notes);
    let mut warnings = Vec::new();
    if ir.metadata.text_truncated {
        warnings.push("the document was too large to read whole; its end is missing".to_string());
    }
    let created_at = ir.metadata.created.as_deref().and_then(parse_document_date);
    Ok(Document { markdown: document::render(&blocks), created_at, warnings })
}

fn elements(elements: &[Element], blocks: &mut Vec<Block>, notes: &mut Vec<Block>, depth: usize) {
    if depth > MAX_NESTING {
        return;
    }
    for element in elements {
        match element {
            Element::Heading(h) => blocks.push(Block::Heading(h.level.clamp(1, 6), spans(&h.content))),
            Element::Paragraph(p) => blocks.push(Block::Paragraph(spans(&p.content))),
            Element::List(list) => list_items(list, 0, blocks, notes),
            Element::Table(table) => {
                let rows: Vec<Vec<String>> = table
                    .rows
                    .iter()
                    .map(|row| {
                        let mut cells = Vec::new();
                        for cell in &row.cells {
                            cells.push(flat_text(&cell.content, depth + 1));
                            // A merged cell: empty cells keep the ones after it in place.
                            cells.extend(std::iter::repeat_n(String::new(), cell.col_span.clamp(1, 64) as usize - 1));
                        }
                        cells
                    })
                    .collect();
                if rows.iter().any(|r| r.iter().any(|c| !c.is_empty())) {
                    blocks.push(Block::Table(rows));
                }
            }
            Element::TextBox(text_box) => self::elements(&text_box.content, blocks, notes, depth + 1),
            Element::Footnote(note) => notes.extend(footnote(note, "", depth)),
            Element::Endnote(note) => notes.extend(footnote(note, "e", depth)),
            Element::CodeBlock(code) => blocks.push(Block::Paragraph(vec![Span::plain(code.content.as_str())])),
            // Images, shapes, breaks, and whatever a later version of the reader adds.
            _ => {}
        }
    }
}

/// Every item as a bullet: the reader does not tell numbered lists from bulleted ones
/// reliably, and a wrong number is worse than a bullet.
fn list_items(list: &List, depth: usize, blocks: &mut Vec<Block>, notes: &mut Vec<Block>) {
    if depth > MAX_NESTING {
        return;
    }
    for item in &list.items {
        let text = flat_text(&item.content, depth);
        if !text.is_empty() {
            blocks.push(Block::ListItem { depth, ordered: false, spans: vec![Span::raw(text)] });
        }
        if let Some(nested) = &item.nested {
            list_items(nested, depth + 1, blocks, notes);
        }
    }
}

fn footnote(note: &Note, prefix: &str, depth: usize) -> Option<Block> {
    let text = flat_text(&note.content, depth + 1);
    (!text.is_empty()).then(|| Block::Footnote(format!("{prefix}{}", note.id), text))
}

fn spans(content: &[InlineContent]) -> Vec<Span> {
    content
        .iter()
        .filter_map(|inline| match inline {
            InlineContent::Text(t) => {
                Some(Span { text: clean(&t.text), bold: t.bold, italic: t.italic, link: t.hyperlink.clone(), raw: false })
            }
            InlineContent::LineBreak => Some(Span::plain("\n")),
            InlineContent::FootnoteRef(r) => Some(Span::raw(format!("[^{}]", r.note_id))),
            InlineContent::EndnoteRef(r) => Some(Span::raw(format!("[^e{}]", r.note_id))),
            // Comment anchors.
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
fn flat_text(content: &[Element], depth: usize) -> String {
    let mut parts = Vec::new();
    collect_inline(content, &mut parts, depth);
    parts.join(" ")
}

fn collect_inline(content: &[Element], parts: &mut Vec<String>, depth: usize) {
    if depth > MAX_NESTING {
        return;
    }
    for element in content {
        let text = match element {
            Element::Heading(h) => document::inline(&spans(&h.content)),
            Element::Paragraph(p) => document::inline(&spans(&p.content)),
            Element::List(list) => {
                for item in &list.items {
                    collect_inline(&item.content, parts, depth + 1);
                }
                continue;
            }
            Element::Table(table) => {
                for cell in table.rows.iter().flat_map(|r| &r.cells) {
                    collect_inline(&cell.content, parts, depth + 1);
                }
                continue;
            }
            Element::TextBox(text_box) => {
                collect_inline(&text_box.content, parts, depth + 1);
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
        assert!(convert(Vec::new()).unwrap_err().starts_with("damaged or not a readable Word file"));
        assert!(convert(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 and nothing else".to_vec()).is_err());
    }

    #[test]
    fn control_characters_are_not_text() {
        assert_eq!(clean("a\tb\u{1e}c\u{7}\u{13}d\ne"), "a b-cd\ne");
    }
}
