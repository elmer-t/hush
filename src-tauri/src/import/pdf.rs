//! PDF files: the text layer, page by page. Read by the `pdf_oxide` crate, chosen on a
//! spike (see docs/decisions.md). A PDF stores placed glyphs, not paragraphs: the crate
//! orders them into lines and blocks, and this module joins the lines of a block into
//! paragraphs again.
//!
//! The text is taken as text, like a `.txt` file: nothing in it is escaped, and there
//! are no headings, tables or links. Pictures are dropped; a PDF that is pictures
//! only (a scan) has no text and is not imported.

use std::time::{Duration, Instant};

use pdf_oxide::PdfDocument;

use super::MAX_TEXT_BYTES;
use super::clean::is_paragraph_line;
use super::document::{Document, parse_document_date};

/// Pages read from one file. The rest is left out, with a warning.
const MAX_PAGES: usize = 2_000;

/// Time spent on one file before the reading stops, with a warning. A page normally
/// takes a few milliseconds; a file made to be slow must not hold a worker for good.
const MAX_TIME: Duration = Duration::from_secs(60);

/// A line is joined to the next one when it is at least this long …
const JOIN_MIN_CHARS: usize = 30;
/// … and reaches this share of the longest line of its block: a line that stops
/// short of the right margin ends a paragraph, or is a heading.
const JOIN_MIN_SHARE: f64 = 0.75;

/// Converts a PDF. The reader wants to own the bytes.
pub fn convert(bytes: Vec<u8>) -> Result<Document, String> {
    let damaged = |e: pdf_oxide::Error| format!("damaged or not a readable PDF ({})", short(&e.to_string()));
    let pdf = PdfDocument::from_bytes(bytes).map_err(damaged)?;
    // A PDF with only an owner password (no printing, no copying) opens with the
    // empty user password; one that needs a password to open does not.
    if pdf.is_encrypted() && !pdf.authenticate(b"").unwrap_or(false) {
        return Err("password-protected".into());
    }
    let page_count = pdf.page_count().map_err(damaged)?;
    let started = Instant::now();
    let (mut pages, mut failed, mut read) = (Vec::new(), 0usize, 0usize);
    let mut size = 0u64;
    for index in 0..page_count.min(MAX_PAGES) {
        // More text than a note holds: the caller turns the file down, so stop here.
        if started.elapsed() > MAX_TIME || size > MAX_TEXT_BYTES {
            break;
        }
        read += 1;
        match pdf.extract_text(index) {
            Ok(text) => {
                let text = page_text(&text);
                size += text.len() as u64;
                if !text.is_empty() {
                    pages.push(text);
                }
            }
            Err(_) => failed += 1,
        }
    }
    if !pages.iter().any(|p| p.chars().any(char::is_alphanumeric)) {
        return Err(if page_count == 0 {
            "no pages in the PDF".into()
        } else if failed == read {
            "damaged or not a readable PDF (no page could be read)".into()
        } else {
            "no text, scanned pages".into()
        });
    }
    let mut warnings = Vec::new();
    if read < page_count {
        warnings.push(format!("only the first {read} of {page_count} pages were read"));
    }
    if failed > 0 {
        warnings.push(format!("{failed} of {read} pages could not be read and are missing"));
    }
    Ok(Document { markdown: pages.join("\n\n") + "\n", created_at: created(&pdf), warnings })
}

/// An error text short enough for a line in the report.
fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(120) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

/// The creation date from the document information, when the file has one.
fn created(pdf: &PdfDocument) -> Option<i64> {
    let info = pdf.resolve_object(pdf.trailer().as_dict()?.get("Info")?).ok()?;
    let date = pdf.resolve_object(info.as_dict()?.get("CreationDate")?).ok()?;
    parse_pdf_date(&String::from_utf8_lossy(date.as_string()?))
}

/// A PDF date, `D:20090401163925-07'00'`: everything after the year is optional.
fn parse_pdf_date(text: &str) -> Option<i64> {
    let text = text.trim().trim_start_matches("D:");
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits < 4 || !text.is_ascii() {
        return None;
    }
    let part = |from: usize, default: &'static str| match text.get(from..from + 2) {
        Some(part) if from + 2 <= digits => part,
        _ => default,
    };
    let zone = match text[digits..].as_bytes() {
        [sign @ (b'+' | b'-'), rest @ ..] => {
            let rest: String = rest.iter().filter(|b| b.is_ascii_digit()).map(|&b| b as char).collect();
            let (hours, minutes) = (rest.get(..2)?, rest.get(2..4).unwrap_or("00"));
            format!("{}{hours}:{minutes}", *sign as char)
        }
        _ => "Z".to_string(),
    };
    let iso = format!(
        "{}-{}-{}T{}:{}:{}{zone}",
        &text[..4],
        part(4, "01"),
        part(6, "01"),
        part(8, "00"),
        part(10, "00"),
        part(12, "00")
    );
    parse_document_date(&iso)
}

/// One page as the reader gives it, as paragraphs: blocks stay apart by a blank line,
/// the wrapped lines of a block are joined, and the page number goes.
fn page_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' | '\u{a0}' => Some(' '),
            '\u{ad}' => None, // soft hyphen
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let mut blocks: Vec<Vec<&str>> = vec![Vec::new()];
    for line in cleaned.lines().map(str::trim_end) {
        match line.trim().is_empty() {
            true if blocks.last().is_some_and(|b| !b.is_empty()) => blocks.push(Vec::new()),
            true => {}
            false => blocks.last_mut().expect("never empty").push(line),
        }
    }
    blocks.retain(|b| !b.is_empty());
    // A page number: the last or the first line of the page, a number and nothing else.
    // A table that ends in such a number loses it; a number in every note is worse.
    let is_page_number = |line: &&str| line.trim().len() <= 4 && line.trim().parse::<u16>().is_ok();
    if blocks.last().and_then(|b| b.last()).is_some_and(is_page_number) {
        blocks.last_mut().expect("checked").pop();
    } else if blocks.first().and_then(|b| b.first()).is_some_and(is_page_number) {
        blocks[0].remove(0);
    }
    blocks.retain(|b| !b.is_empty());
    blocks.iter().map(|b| join_lines(b)).collect::<Vec<_>>().join("\n\n")
}

/// The lines of one block with the wrapped ones joined.
fn join_lines(lines: &[&str]) -> String {
    let width = lines.iter().map(|l| l.trim().chars().count()).max().unwrap_or(0);
    let mut out = String::new();
    let mut previous: Option<&str> = None;
    for line in lines {
        let wrapped = previous.is_some_and(|p| {
            let chars = p.trim().chars().count();
            chars >= JOIN_MIN_CHARS && chars as f64 >= width as f64 * JOIN_MIN_SHARE && is_paragraph_line(p)
        }) && is_paragraph_line(line);
        match previous {
            None => out.push_str(line.trim_end()),
            Some(p) if wrapped => {
                // A word broken at the line end that the reader left broken.
                let broken = p.ends_with('-') && p.chars().rev().nth(1).is_some_and(char::is_alphabetic);
                if !broken {
                    out.push(' ');
                }
                out.push_str(line.trim());
            }
            Some(_) => {
                out.push('\n');
                out.push_str(line.trim_end());
            }
        }
        previous = Some(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_lines_become_paragraphs() {
        let page = "Morning\nThe left column starts here and tells about the\nmorning boat. It leaves the quay at seven and\ntakes the long channel.\nThe next paragraph follows in the same block and\nends here.\n\n\n- one\n- two\n7\n";
        assert_eq!(
            page_text(page),
            "Morning\nThe left column starts here and tells about the morning boat. It leaves the quay at seven and takes the long channel.\nThe next paragraph follows in the same block and ends here.\n\n- one\n- two"
        );
    }

    #[test]
    fn a_word_left_broken_is_joined_without_a_space() {
        assert_eq!(
            join_lines(&["The compiler emits code for dynamically-", "typed languages at run time, and then"]),
            "The compiler emits code for dynamically-typed languages at run time, and then"
        );
    }

    #[test]
    fn short_lines_stay_lines() {
        let address = "Harbour office\nQuay 4\nVlieland";
        assert_eq!(page_text(address), address);
        assert_eq!(page_text("12"), "", "a page that is only its number");
        assert_eq!(page_text("a\u{0}b\tc\u{ad}d"), "ab cd");
    }

    #[test]
    fn pdf_dates_are_read() {
        assert_eq!(parse_pdf_date("D:20090401163925-07'00'"), parse_document_date("2009-04-01T16:39:25-07:00"));
        assert_eq!(parse_pdf_date("D:20261212103141Z'"), parse_document_date("2026-12-12T10:31:41Z"));
        assert_eq!(parse_pdf_date("D:2004"), parse_document_date("2004-01-01T00:00:00Z"));
        assert_eq!(parse_pdf_date("20040312"), parse_document_date("2004-03-12T00:00:00Z"));
        assert_eq!(parse_pdf_date("D:19700101000000Z"), None, "an unset date");
        assert_eq!(parse_pdf_date("D:2004131"), None);
        assert_eq!(parse_pdf_date("last Tuesday"), None);
        assert_eq!(parse_pdf_date(""), None);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(convert(Vec::new()).unwrap_err().starts_with("damaged or not a readable PDF"));
        assert!(convert(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n1 0 obj".to_vec()).is_err());
    }
}
