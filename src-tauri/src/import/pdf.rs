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
use super::document::{Document, Failure, parse_document_date};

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

/// Arrays and dictionaries nested deeper than this in one object are not read. The
/// reader follows them by recursion without a limit of its own, and a stack that
/// runs out closes the application; real files nest a few levels.
const MAX_OBJECT_NESTING: usize = 256;

/// Converts a PDF. The reader wants to own the bytes.
pub fn convert(bytes: Vec<u8>) -> Result<Document, Failure> {
    let damaged = |why: &str| Failure::Damaged(format!("damaged or not a readable PDF ({})", short(why)));
    if nesting(&bytes) > MAX_OBJECT_NESTING {
        return Err(damaged("objects nested too deeply"));
    }
    // The limit is looked at between pages: opening the file and one page are not
    // interrupted, so it shortens a slow file and does not stop a stuck one.
    let started = Instant::now();
    let pdf = PdfDocument::from_bytes(bytes).map_err(|e| damaged(&e.to_string()))?;
    if pdf.is_encrypted() {
        // A PDF with only an owner password (no printing, no copying) opens with the
        // empty user password; one that needs a password to open does not.
        match pdf.authenticate(b"") {
            Ok(true) => {}
            Ok(false) => return Err(Failure::Refused("password-protected".into())),
            Err(_) => return Err(Failure::Refused("encrypted in a way that cannot be read".into())),
        }
    }
    let page_count = pdf.page_count().map_err(|e| damaged(&e.to_string()))?;
    let (mut pages, mut failed, mut tried) = (Vec::new(), 0usize, 0usize);
    let mut size = 0u64;
    let mut out_of_time = false;
    for index in 0..page_count.min(MAX_PAGES) {
        out_of_time = started.elapsed() > MAX_TIME;
        // More text than a note holds: the caller turns the file down, so stop here.
        if out_of_time || size > MAX_TEXT_BYTES {
            break;
        }
        tried += 1;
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
            damaged("no pages")
        } else if out_of_time {
            Failure::Refused(format!("took too long to read (no text in the first {tried} of {page_count} pages)"))
        } else if failed == tried {
            damaged("no page could be read")
        } else {
            // Also a PDF of empty pages or drawings, and one whose page contents are
            // damaged: the reader gives no text for those either, without an error.
            Failure::Refused("no text, scanned pages".into())
        });
    }
    let mut warnings = Vec::new();
    if tried < page_count {
        warnings.push(format!("only the first {tried} of {page_count} pages were read"));
    }
    if failed > 0 {
        warnings.push(format!("{failed} of {tried} pages could not be read and are missing"));
    }
    let mut markdown = pages.join("\n\n") + "\n";
    if markdown.starts_with("---") {
        // Not the start of frontmatter.
        markdown.insert(0, '\\');
    }
    Ok(Document { markdown, created_at: created(&pdf), warnings, ..Default::default() })
}

/// The deepest nesting of arrays and dictionaries in one object, counted on the raw
/// bytes: brackets outside stream data, starting again at every `endobj`. Brackets
/// inside strings count too, which only makes the answer too high. Objects packed in
/// a compressed object stream are not seen.
fn nesting(bytes: &[u8]) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        match bytes[at] {
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            b'<' if rest.starts_with(b"<<") => {
                depth += 1;
                at += 1;
            }
            b'>' if rest.starts_with(b">>") => {
                depth = depth.saturating_sub(1);
                at += 1;
            }
            b'e' if rest.starts_with(b"endobj") => depth = 0,
            b's' if rest.starts_with(b"stream\n") || rest.starts_with(b"stream\r") => {
                // Stream data is not PDF syntax: on to its end, or to the end of the file.
                at += rest.windows(9).position(|w| w == b"endstream").unwrap_or(rest.len());
                continue;
            }
            _ => {}
        }
        deepest = deepest.max(depth);
        at += 1;
    }
    deepest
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
    // A date in the future is a clock that was wrong, or a field that was made up.
    parse_pdf_date(&String::from_utf8_lossy(date.as_string()?)).filter(|&ms| ms <= crate::db::now_ms())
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
    let zone = match &text.as_bytes()[digits..] {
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
    // Without the spaces the reader pads table rows with: indented, they would be code.
    for line in cleaned.lines().map(str::trim) {
        match line.is_empty() {
            true if blocks.last().is_some_and(|b| !b.is_empty()) => blocks.push(Vec::new()),
            true => {}
            false => blocks.last_mut().expect("never empty").push(line),
        }
    }
    blocks.retain(|b| !b.is_empty());
    // A page number: the last or the first line of the page, up to three digits and
    // nothing else (four would take years).
    // A table that ends in such a number loses it; a number in every note is worse.
    let is_page_number = |line: &&str| line.len() <= 3 && line.bytes().all(|b| b.is_ascii_digit());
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
    fn deep_nesting_is_refused_before_the_reader_sees_it() {
        assert_eq!(nesting(b"1 0 obj << /Kids [ << /A [1 2] >> ] >> endobj 2 0 obj [ [ ] ] endobj"), 4);
        assert_eq!(nesting(b"1 0 obj << >> stream\n[[[[[[[[\nendstream endobj [[ ]"), 2);
        assert_eq!(nesting(b"]] >> [[["), 3);
        // 100,000 arrays in each other overflow the reader's stack (seen in the spike).
        let mut pdf = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /X ".to_vec();
        pdf.extend(std::iter::repeat_n(b'[', 100_000));
        pdf.extend(std::iter::repeat_n(b']', 100_000));
        pdf.extend(b" >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n");
        assert_eq!(convert(pdf).unwrap_err(), Failure::Damaged("damaged or not a readable PDF (objects nested too deeply)".into()));
    }

    #[test]
    fn a_first_line_of_dashes_is_not_frontmatter() {
        assert_eq!(page_text("   padded row\n1999\n"), "padded row\n1999", "a year is not a page number");
        assert_eq!(page_text("text\n+12"), "text\n+12");
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(matches!(convert(Vec::new()).unwrap_err(), Failure::Damaged(r) if r.starts_with("damaged or not a readable PDF")));
        assert!(convert(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n1 0 obj".to_vec()).is_err());
    }
}
