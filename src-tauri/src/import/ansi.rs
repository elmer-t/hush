//! DOS text with ANSI escape sequences (`.ans`): screens drawn for a terminal in code
//! page 437. The escape sequences (colours, cursor moves) are taken out and the text
//! is kept in a code block, so what was drawn in columns stays in columns.

use super::document::Document;
use super::MAX_TEXT_BYTES;
use super::formats;

/// Code page 437, bytes 0x80 to 0xFF.
const CP437_HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// A byte of code page 437 as a char.
pub(super) fn cp437(byte: u8) -> char {
    static HIGH: std::sync::LazyLock<Vec<char>> = std::sync::LazyLock::new(|| CP437_HIGH.chars().collect());
    match byte {
        0x80..=0xFF => HIGH.get((byte - 0x80) as usize).copied().unwrap_or(' '),
        _ => byte as char,
    }
}

/// The widest jump a "cursor forward" sequence may make.
const MAX_FORWARD: usize = 200;

/// Whether the start of a file holds an ANSI escape sequence (`ESC [`) and the file
/// is not UTF-8 text with letters beyond ASCII: that is a terminal capture of today,
/// and reading it as code page 437 would garble it.
pub fn has_escape_sequence(head: &[u8]) -> bool {
    let modern = !head.is_ascii()
        && match std::str::from_utf8(head) {
            Ok(_) => true,
            // The head may end in the middle of a character.
            Err(e) => e.error_len().is_none(),
        };
    !modern && head[..head.len().min(512)].windows(2).any(|w| w == b"\x1b[")
}

pub fn convert(bytes: &[u8]) -> Result<Document, String> {
    let text = to_text(bytes);
    if text.trim().is_empty() {
        return Err("no text in the file".into());
    }
    Ok(Document { markdown: formats::fenced(&text, ""), ..Default::default() })
}

/// The width of the screen these files were drawn for: a line that reaches it goes
/// on at the start of the next one.
const COLUMNS: usize = 80;

/// The text of the screen. "Cursor forward" becomes spaces, as it is how such files
/// write gaps; other cursor moves are dropped, so a screen drawn out of order comes
/// out in the order it was written.
fn to_text(bytes: &[u8]) -> String {
    let high: Vec<char> = CP437_HIGH.chars().collect();
    // Ctrl-Z ends a DOS text file; a SAUCE record with the artist's name follows it.
    let bytes = bytes.split(|&b| b == 0x1A).next().unwrap_or_default();
    let mut out = String::with_capacity(bytes.len());
    let (mut column, mut wrapped) = (0usize, false);
    let mut at = 0;
    while at < bytes.len() {
        // "Cursor forward" makes more text than the file holds: no further than a note.
        if out.len() as u64 > MAX_TEXT_BYTES {
            break;
        }
        let byte = bytes[at];
        at += 1;
        let glyph = match byte {
            0x1B if bytes.get(at) == Some(&b'[') => {
                let start = at + 1;
                let mut end = start;
                // Parameters and intermediates, then one final byte.
                while bytes.get(end).is_some_and(|b| (0x20..=0x3F).contains(b)) {
                    end += 1;
                }
                at = end;
                // A sequence that breaks off takes nothing with it.
                if bytes.get(end).is_some_and(|b| (0x40..=0x7E).contains(b)) {
                    at += 1;
                }
                if bytes.get(end) == Some(&b'C') {
                    let count = std::str::from_utf8(&bytes[start..end]).ok().and_then(|n| n.parse().ok()).unwrap_or(1usize);
                    // The cursor stops in the last column.
                    let count = count.clamp(1, MAX_FORWARD).min((COLUMNS - 1).saturating_sub(column));
                    out.extend(std::iter::repeat_n(' ', count));
                    column += count;
                }
                continue;
            }
            // Another escape: it and the byte after it.
            0x1B => {
                at = (at + 1).min(bytes.len());
                continue;
            }
            b'\n' => {
                // The line break that follows a full line is the wrap already made.
                if !wrapped {
                    out.push('\n');
                }
                (column, wrapped) = (0, false);
                continue;
            }
            b'\t' => ' ',
            0x00..=0x1F | 0x7F => continue,
            0x20..=0x7E => byte as char,
            _ => high[(byte - 0x80) as usize],
        };
        out.push(glyph);
        column += 1;
        wrapped = column >= COLUMNS;
        if wrapped {
            out.push('\n');
            column = 0;
        }
    }
    out.lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_complete() {
        assert_eq!(CP437_HIGH.chars().count(), 128);
    }

    #[test]
    fn escapes_go_and_the_columns_stay() {
        let screen = b"\x1b[2J\x1b[1;33m\xC9\xCD\xCD\xCD\xBB\x1b[0m\r\n\xBA\x1b[3C\xBA  caf\x82\r\n\xC8\xCD\xCD\xCD\xBC\r\n\x1aSAUCE00title";
        assert_eq!(to_text(screen), "╔═══╗\n║   ║  café\n╚═══╝");
        assert_eq!(convert(screen).unwrap().markdown, "```\n╔═══╗\n║   ║  café\n╚═══╝\n```\n");
    }

    #[test]
    fn damaged_sequences_do_not_panic() {
        for bytes in [&b"\x1b"[..], b"\x1b[", b"\x1b[12", b"\x1b[999999999999999999999C", b"a\x1b", b"\x1b[;;;", b"\xff\x1b[C"] {
            let _ = to_text(bytes);
        }
        assert_eq!(to_text(b"\x1b[99999C|"), format!("{}|", " ".repeat(COLUMNS - 1)), "no further than the last column");
        assert_eq!(to_text(b"a\x1b[\nb"), "a\nb", "a sequence that breaks off takes nothing with it");
        assert!(convert(b"\x1b[2J\x1b[0m\r\n").is_err());
    }

    #[test]
    fn a_full_line_wraps_at_eighty_columns() {
        let mut screen = vec![b'x'; 80];
        screen.extend(b"\r\n");
        screen.extend(vec![b'y'; 85]);
        let text = to_text(&screen);
        assert_eq!(text.lines().map(str::len).collect::<Vec<_>>(), [80, 80, 5]);
    }

    #[test]
    fn utf8_text_with_colour_codes_is_not_dos_text() {
        assert!(!has_escape_sequence("\x1b[1mcafé\x1b[0m".as_bytes()));
        assert!(has_escape_sequence(b"\x1b[1mcaf\x82\x1b[0m"), "code page 437");
        assert!(has_escape_sequence(b"\x1b[1mcafe\x1b[0m"), "ASCII");
    }

    #[test]
    fn sequences_are_found_at_the_start_only() {
        assert!(has_escape_sequence(b"hello \x1b[1m"));
        assert!(!has_escape_sequence(b"hello [1m"));
        let mut late = vec![b'a'; 600];
        late.extend(b"\x1b[1m");
        assert!(!has_escape_sequence(&late));
    }
}
