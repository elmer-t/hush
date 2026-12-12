//! DOS text with ANSI escape sequences (`.ans`): screens drawn for a terminal in code
//! page 437. The escape sequences (colours, cursor moves) are taken out and the text
//! is kept in a code block, so what was drawn in columns stays in columns.

use super::document::Document;
use super::formats;

/// Code page 437, bytes 0x80 to 0xFF.
const CP437_HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// The widest jump a "cursor forward" sequence may make.
const MAX_FORWARD: usize = 200;

/// Whether the start of a file holds an ANSI escape sequence (`ESC [`).
pub fn has_escape_sequence(head: &[u8]) -> bool {
    head[..head.len().min(512)].windows(2).any(|w| w == b"\x1b[")
}

pub fn convert(bytes: &[u8]) -> Result<Document, String> {
    let text = to_text(bytes);
    if text.trim().is_empty() {
        return Err("no text in the file".into());
    }
    Ok(Document { markdown: formats::fenced(&text, ""), ..Default::default() })
}

/// The text of the screen. "Cursor forward" becomes spaces, as it is how such files
/// write gaps; other cursor moves are dropped, so a screen drawn out of order comes
/// out in the order it was written.
fn to_text(bytes: &[u8]) -> String {
    let high: Vec<char> = CP437_HIGH.chars().collect();
    // Ctrl-Z ends a DOS text file; a SAUCE record with the artist's name follows it.
    let bytes = bytes.split(|&b| b == 0x1A).next().unwrap_or_default();
    let mut out = String::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        at += 1;
        match byte {
            0x1B if bytes.get(at) == Some(&b'[') => {
                let start = at + 1;
                let mut end = start;
                // Parameters and intermediates, then one final byte.
                while bytes.get(end).is_some_and(|b| (0x20..=0x3F).contains(b)) {
                    end += 1;
                }
                if bytes.get(end) == Some(&b'C') {
                    let count = std::str::from_utf8(&bytes[start..end]).ok().and_then(|n| n.parse().ok()).unwrap_or(1usize);
                    out.extend(std::iter::repeat_n(' ', count.clamp(1, MAX_FORWARD)));
                }
                at = (end + 1).min(bytes.len());
            }
            // Another escape: it and the byte after it.
            0x1B => at = (at + 1).min(bytes.len()),
            b'\n' | b'\t' => out.push(byte as char),
            0x00..=0x1F | 0x7F => {}
            0x20..=0x7E => out.push(byte as char),
            _ => out.push(high[(byte - 0x80) as usize]),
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
        assert_eq!(to_text(b"\x1b[99999C|").len(), MAX_FORWARD + 1);
        assert!(convert(b"\x1b[2J\x1b[0m\r\n").is_err());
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
