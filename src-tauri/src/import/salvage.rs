//! Text pulled out of document formats that have no reader here: Works, WordPerfect,
//! Windows Write, Word for DOS and Word 2, and Word files the Word reader gives up on.
//! These formats store most of their text uncompressed. The text is found, not parsed:
//! formatting is lost and stray characters are likely, and the note says so.
//!
//! Nothing here trusts the file: a position from the file is checked before it is
//! used, and what comes out is only kept when it reads as prose ([`is_prose`]).

use super::document::{self, Block, Document, Span};
use super::{MAX_TEXT_BYTES, ansi, formats};

/// The extensions of document formats whose text may be salvaged.
const EXTENSIONS: &[&str] = &["wps", "wpd", "wri", "wrd", "doc", "dot", "wbk"];
/// The fewest bytes of text in a row that are looked at.
const MIN_RUN_BYTES: usize = 12;
/// The fewest UTF-16 characters in a row that are looked at.
const MIN_WIDE_CHARS: usize = 6;
/// The fewest words a line needs to count as a sentence. Names of fonts and styles
/// have fewer.
const MIN_SENTENCE_WORDS: usize = 5;
/// The fewest letters the text of a file must have to become a note, when the text
/// is searched for in the whole file.
const MIN_LETTERS: usize = 200;
/// The same when the format says where its text is: a short letter is a note too.
const MIN_LETTERS_IN_PLACE: usize = 40;
/// Of the tokens that could be words, the share (in percent) that must look like one.
const MIN_WORD_SHARE: usize = 70;
/// Of the words, the share (in percent) that must be of three letters or fewer, and
/// the most letters a word may have on average: letters without a language have few
/// short words and long ones.
const MIN_SHORT_WORD_SHARE: usize = 10;
const MAX_MEAN_WORD_LETTERS: usize = 8;
/// A line up to this long that occurs again is a header or a footer, and is kept once.
const MAX_REPEATED_LINE_CHARS: usize = 80;

/// A document format that is salvaged, by the start of the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    WordPerfect,
    /// Windows Write, or Word for DOS: the same signature.
    Write,
    Word2,
    /// A Works file or an old Word file in an OLE container.
    Ole,
}

impl Kind {
    fn name(self, ext: &str) -> &'static str {
        match self {
            Kind::WordPerfect => "WordPerfect document",
            Kind::Write => "Windows Write or Word for DOS document",
            Kind::Word2 => "Word 2 document",
            Kind::Ole if ext == "wps" => "Works document",
            Kind::Ole if formats::is_word_binary(ext) => "Word document of an old version",
            Kind::Ole => "Office document",
        }
    }
}

/// Which kind of salvage the file with extension `ext` that starts with `head` gets.
/// `None` for anything else: a file is salvaged only behind a document's extension
/// and with the signature of a document format. Media, programs, archives and files
/// of unknown make are never searched for text, whatever their name.
pub fn kind(ext: &str, head: &[u8]) -> Option<Kind> {
    if !EXTENSIONS.contains(&ext) {
        return None;
    }
    if head.starts_with(formats::OLE_MAGIC) {
        Some(Kind::Ole)
    } else if head.starts_with(formats::WORDPERFECT_MAGIC) {
        // Byte 9 is the kind of file: 10 is a document; macros and dictionaries are not.
        (head.get(9) == Some(&10)).then_some(Kind::WordPerfect)
    } else if formats::WRITE_MAGIC.iter().any(|magic| head.starts_with(magic)) {
        Some(Kind::Write)
    } else if head.starts_with(formats::WORD2_MAGIC) {
        Some(Kind::Word2)
    } else {
        None
    }
}

/// The text of the file `bytes` as a note marked as salvaged, or why there is none.
pub fn convert(kind: Kind, ext: &str, bytes: &[u8]) -> Result<Document, String> {
    let lines = match kind {
        Kind::WordPerfect => wordperfect(bytes)?,
        // The text area the header names: outside it are fonts and styles.
        Kind::Write => {
            let dos = write_is_dos(bytes);
            text_area(bytes, Some(128), le32(bytes, 14), dos).unwrap_or_else(|| prose(runs(bytes, Some(dos)), MIN_LETTERS))
        }
        Kind::Word2 => {
            // From `fcMin`, as long as the main text is (`ccpText`): headers and
            // footers follow it. Without that length, up to `fcMac`.
            let start = le32(bytes, 0x18);
            let main = start.zip(le32(bytes, 0x34)).and_then(|(start, length)| start.checked_add(length)).filter(|end| *end > 0);
            let end = main.filter(|end| le32(bytes, 0x1C).is_some_and(|all| *end <= all)).or(le32(bytes, 0x1C));
            text_area(bytes, start, end, false).unwrap_or_else(|| prose(runs(bytes, Some(false)), MIN_LETTERS))
        }
        Kind::Ole => prose(runs(bytes, None), MIN_LETTERS),
    };
    let Some(lines) = lines else {
        return Err(format!("{}: no reader for this format, and too little readable text in it to salvage", kind.name(ext)));
    };
    let blocks: Vec<Block> = lines.into_iter().map(|line| Block::Paragraph(vec![Span::plain(line)])).collect();
    Ok(Document {
        markdown: document::render(&blocks),
        warnings: vec![format!(
            "text salvaged from a {} without a reader for the format: formatting is lost and stray characters are likely",
            kind.name(ext)
        )],
        fields: vec![("import", "salvaged".into())],
        // The mark is not a rule's to change.
        fields_win: true,
        ..Default::default()
    })
}

fn le16(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn le32(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// Whether a file with the Write signature is a Word for DOS file: Write counts its
/// pages of 128 bytes at offset 96, Word for DOS leaves that 0.
fn write_is_dos(bytes: &[u8]) -> bool {
    le16(bytes, 96) == Some(0)
}

/// The prose between `start` and `end` of the file. The outer `None` says the
/// header's word on where the text is does not hold (the file is cut off or
/// damaged); the inner one that what is there is no prose.
fn text_area(bytes: &[u8], start: Option<usize>, end: Option<usize>, dos: bool) -> Option<Option<Vec<String>>> {
    let area = bytes.get(start?..end?).filter(|area| !area.is_empty())?;
    Some(prose(runs(area, Some(dos)), MIN_LETTERS_IN_PLACE))
}

/// Whether a byte is text in every 8-bit code page: printable ASCII and white space.
fn is_plain(byte: u8) -> bool {
    matches!(byte, 0x20..=0x7E | b'\t' | b'\n' | b'\r')
}

/// The stretches of `bytes` that are text: 8-bit (Windows-1252 or the DOS code page
/// 437, whichever the accented letters fit; `dos` says so when the format does) and
/// UTF-16LE.
fn runs(bytes: &[u8], dos: Option<bool>) -> Vec<String> {
    // A byte above ASCII is text only next to a letter: an accented letter in a
    // word, a typographic quote at its edge. Random bytes are not.
    let letter = |at: usize| bytes.get(at).is_some_and(|b| b.is_ascii_alphabetic());
    let plain = |at: usize| bytes.get(at).is_some_and(|b| is_plain(*b));
    let is_text = |at: usize| match bytes[at] {
        byte if is_plain(byte) => true,
        // The quotes, dashes and ellipsis of Windows-1252 also stand between spaces.
        0x85 | 0x91..=0x97 | 0xA0 | 0xAB | 0xBB if plain(at + 1) && at > 0 && plain(at - 1) => true,
        0x80..=0xFF => letter(at + 1) || (at > 0 && letter(at - 1)) || (at > 1 && bytes[at - 1] >= 0x80 && letter(at - 2)),
        _ => false,
    };
    // A UTF-16 character of the first 256: its high byte is 0.
    let latin = |at: usize| match (bytes.get(at), bytes.get(at + 1)) {
        (Some(&low), Some(0)) if is_plain(low) || low >= 0xA0 => char::from_u32(low as u32),
        _ => None,
    };
    // Inside UTF-16 text also Latin Extended-A, and the dashes and quotes of General
    // Punctuation. Not at its start: two spaces are the bytes of U+2020.
    let wide = |at: usize| match (bytes.get(at), bytes.get(at + 1)) {
        (Some(&low), Some(1)) => char::from_u32(0x100 + low as u32),
        (Some(&low @ 0x10..=0x26), Some(0x20)) => char::from_u32(0x2000 + low as u32),
        _ => latin(at),
    };
    let starts_wide = |at: usize| latin(at).is_some() && latin(at + 2).is_some();
    /// A run as it is found: UTF-16 is decoded at once, 8-bit text when the code page is known.
    enum Found {
        Wide(String),
        Narrow(std::ops::Range<usize>),
    }
    let mut found: Vec<Found> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        // UTF-16 first: its zero bytes would cut 8-bit text into single letters.
        if starts_wide(at) {
            let mut text = String::new();
            while let Some(c) = wide(at) {
                text.push(c);
                at += 2;
            }
            if text.chars().count() >= MIN_WIDE_CHARS {
                found.push(Found::Wide(text));
            }
        } else if is_text(at) {
            let start = at;
            while at < bytes.len() && is_text(at) && !starts_wide(at) {
                at += 1;
            }
            if at - start >= MIN_RUN_BYTES {
                found.push(Found::Narrow(start..at));
            }
            at = at.max(start + 1);
        } else {
            at += 1;
        }
    }
    let narrow = || found.iter().filter_map(|run| if let Found::Narrow(range) = run { bytes.get(range.clone()) } else { None });
    let dos = dos.unwrap_or_else(|| looks_like_dos(narrow()));
    let decode = |byte: u8| if dos { ansi::cp437(byte) } else { formats::cp1252(byte) };
    found
        .iter()
        .map(|run| match run {
            Found::Wide(text) => text.clone(),
            Found::Narrow(range) => bytes.get(range.clone()).unwrap_or_default().iter().map(|b| decode(*b)).collect(),
        })
        .collect()
}

/// Whether the bytes above ASCII in the 8-bit runs are the accented letters of the
/// DOS code pages 437 and 850 (which agree on them) and not those of Windows-1252.
/// In a word, `0x82` is `é` in DOS text and no letter in Windows text; `0xE9` is `é`
/// in Windows text and a Greek letter in DOS text.
fn looks_like_dos<'a>(runs: impl Iterator<Item = &'a [u8]>) -> bool {
    let (mut dos, mut windows) = (0usize, 0usize);
    for run in runs {
        // Only runs of several words have a say: noise has letters next to high bytes too.
        if run.iter().filter(|b| **b == b' ').count() < 4 {
            continue;
        }
        for (i, byte) in run.iter().enumerate() {
            let in_word = i > 0 && run[i - 1].is_ascii_alphabetic();
            match byte {
                // Not 0x85 and 0x91 to 0x97: Windows has its quotes and dashes there.
                0x80..=0x84 | 0x86..=0x90 | 0x98..=0x9A | 0xA0..=0xA5 if in_word => dos += 1,
                0xC0..=0xFF if in_word => windows += 1,
                _ => {}
            }
        }
    }
    dos > windows
}

/// What a token of a line is.
#[derive(PartialEq)]
enum Token {
    /// Reads as a word of a language.
    Word,
    /// A number, a date, a single letter: says nothing either way.
    Neutral,
    /// Letters and signs that are no word.
    Noise,
}

fn token(raw: &str) -> Token {
    let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
    if word.is_empty() {
        return if raw.chars().count() <= 2 { Token::Neutral } else { Token::Noise };
    }
    let count = word.chars().count();
    if word.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '/' | '-' | ':')) || count == 1 {
        return Token::Neutral;
    }
    let inner = |c: char| matches!(c, '\'' | '’' | '-');
    if count > 24 || !word.chars().all(|c| c.is_alphabetic() || inner(c)) {
        return Token::Noise;
    }
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    let upper = letters.iter().filter(|c| c.is_uppercase()).count();
    // all lower, ALL UPPER, or Capitalised
    let cased = upper == 0 || upper == letters.len() || (upper == 1 && letters.first().is_some_and(|c| c.is_uppercase()));
    let vowel = |c: &char| !c.is_ascii() || matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
    if cased && (count < 3 || letters.iter().any(vowel)) { Token::Word } else { Token::Noise }
}

/// How many of the tokens of `line` are words and how many are noise.
fn words_and_noise(line: &str) -> (usize, usize) {
    line.split_whitespace().fold((0, 0), |(words, noise), raw| match token(raw) {
        Token::Word => (words + 1, noise),
        Token::Noise => (words, noise + 1),
        Token::Neutral => (words, noise),
    })
}

/// The lines of the runs that read as prose, in order, or `None` when there is too
/// little of it to be a note. A run is kept when one of its lines is a sentence;
/// then its short lines (headings, names in a list) are kept with it. A run without
/// one is the name of a font or a style, or bytes that happen to be letters.
fn prose(runs: Vec<String>, min_letters: usize) -> Option<Vec<String>> {
    use std::hash::{BuildHasher, RandomState};
    let hasher = RandomState::new();
    let mut lines: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut kept = 0usize;
    for run in runs {
        // More than a note holds: it is refused for its size, so no need for the rest.
        if kept as u64 > MAX_TEXT_BYTES {
            break;
        }
        // The bytes next to text are often printable by chance: not signs that open
        // or close a sentence, so not part of it.
        let text = run
            .trim_start_matches(|c: char| !c.is_alphanumeric() && !"(\"'“‘„«[-•*#¿¡".contains(c))
            .trim_end_matches(|c: char| !c.is_alphanumeric() && !".!?)\"'”’»:;,]…%".contains(c));
        // Nor is an accented letter in front of a capital.
        let mut start = text.chars();
        let text = match (start.next(), start.next()) {
            (Some(first), Some(second)) if !first.is_ascii() && first.is_alphabetic() && second.is_uppercase() => &text[first.len_utf8()..],
            _ => text,
        };
        let run_lines: Vec<String> = text
            .split(['\n', '\r', '\u{c}'])
            .map(|line| line.replace('\u{ad}', "").split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|line| !line.is_empty())
            .collect();
        let is_sentence = |line: &String| {
            let (words, noise) = words_and_noise(line);
            words >= MIN_SENTENCE_WORDS && words * 100 >= (words + noise) * MIN_WORD_SHARE
        };
        if !run_lines.iter().any(is_sentence) {
            continue;
        }
        for line in run_lines {
            let (words, noise) = words_and_noise(&line);
            // A line of the run that is noise itself (a field code, a file path).
            if words == 0 && noise > 0 {
                continue;
            }
            // The same line again is a header or a footer: kept once. A short line
            // (a salutation, a list of yes and no) and a paragraph may repeat.
            let repeats = (20..=MAX_REPEATED_LINE_CHARS).contains(&line.chars().count());
            if !repeats || seen.insert(hasher.hash_one(&line)) {
                kept += line.len();
                lines.push(line);
            }
        }
    }
    is_prose(&lines, min_letters).then_some(lines)
}

/// Whether `lines` are enough real text for a note: at least `min_letters` letters,
/// and most of the tokens words.
fn is_prose(lines: &[String], min_letters: usize) -> bool {
    let letters: usize = lines.iter().map(|line| line.chars().filter(|c| c.is_alphabetic()).count()).sum();
    let (words, noise) = lines.iter().map(|line| words_and_noise(line)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let word_letters = |raw: &str| raw.chars().filter(|c| c.is_alphabetic()).count();
    let (short, long_letters) = lines
        .iter()
        .flat_map(|line| line.split_whitespace())
        .filter(|raw| token(raw) == Token::Word)
        .fold((0, 0), |(short, letters), raw| (short + usize::from(word_letters(raw) <= 3), letters + word_letters(raw)));
    letters >= min_letters
        && words * 100 >= (words + noise) * MIN_WORD_SHARE
        && short * 100 >= words * MIN_SHORT_WORD_SHARE
        && long_letters <= words * MAX_MEAN_WORD_LETTERS
}

/// The text of a WordPerfect 5 or 6 document. Its text has control codes in it, of
/// one byte and of several; the common ones are mapped (returns, tabs, hyphens,
/// accented letters), the others are stepped over by their length, so the words
/// around them stay whole.
fn wordperfect(bytes: &[u8]) -> Result<Option<Vec<String>>, String> {
    if le16(bytes, 12).is_some_and(|key| key != 0) {
        return Err("password-protected".into());
    }
    let body = le32(bytes, 4).and_then(|start| bytes.get(start..)).unwrap_or_default();
    // Byte 10 is the major version: 0 for WordPerfect 5, 2 for 6 and later.
    let text = if bytes.get(10) == Some(&0) { wordperfect_5(body) } else { wordperfect_6(body) };
    let lines: Vec<String> =
        text.split('\n').map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    Ok(is_prose(&lines, MIN_LETTERS_IN_PLACE).then_some(lines))
}

/// A character of WordPerfect's own character sets, as far as they are mapped: the
/// accented letters of set 1 and the quotes and dashes of set 4.
fn wordperfect_char(set: u8, code: u8) -> Option<char> {
    const ACCENTED: &str = "ÁáÂâÄäÀàÅåÆæÇçÉéÊêËëÈèÍíÎîÏïÌìÑñÓóÔôÖöÒòÚúÛûÜüÙùŸÿÃãĐđØøÕõÝýÐðÞþ";
    match (set, code) {
        (1, 9) => Some('’'),
        (1, 23) => Some('ß'),
        (1, 26..) => ACCENTED.chars().nth(code as usize - 26),
        (4, 28 | 29) => Some('\''),
        (4, 30..=32) => Some('"'),
        (4, 33 | 34) => Some('-'),
        _ => None,
    }
}

fn wordperfect_5(body: &[u8]) -> String {
    /// The lengths of the functions 0xC0 to 0xC7, which have a fixed one.
    const FIXED: [usize; 8] = [4, 9, 11, 3, 3, 5, 6, 7];
    let mut text = String::new();
    let mut at = 0;
    while let Some(&byte) = body.get(at) {
        at += 1;
        match byte {
            0x20..=0x7E => text.push(byte as char),
            // Hard return and hard page.
            0x0A | 0x0C | 0x99 => text.push('\n'),
            // Soft return, soft page, the returns WordPerfect may take away, a tab, a hard space.
            0x0D | 0x0B | 0x09 | 0x90..=0x98 | 0xA0 => text.push(' '),
            0xA9..=0xAB => text.push('-'),
            0xC0..=0xC7 => {
                let length = FIXED[(byte - 0xC0) as usize];
                // A function ends in its own code; one that does not is a stray byte.
                if body.get(at + length - 2) != Some(&byte) {
                    continue;
                }
                match byte {
                    0xC0 => text.extend(wordperfect_char(body[at + 1], body[at])),
                    0xC1 | 0xC2 => text.push(' '),
                    _ => {}
                }
                at += length - 1;
            }
            // A function with its length in it: code, kind, length, …, kind, code.
            0xD0..=0xFF => {
                let Some(length) = le16(body, at + 1) else { continue };
                if body.get(at + 2 + length) == Some(&byte) {
                    at += 3 + length;
                }
            }
            _ => {}
        }
    }
    text
}

fn wordperfect_6(body: &[u8]) -> String {
    /// The lengths of the functions 0xF0 to 0xFE, which have a fixed one.
    const FIXED: [usize; 15] = [4, 5, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 8, 8];
    let mut text = String::new();
    // Text that was deleted and can be brought back stands in the file, between marks.
    let mut deleted = false;
    let mut at = 0;
    while let Some(&byte) = body.get(at) {
        at += 1;
        match byte {
            0x00..=0xCF if deleted => {}
            0x21..=0x7E => text.push(byte as char),
            // Spaces are 0x80 in WordPerfect 6; 0x81 is a hard space.
            0x20 | 0x80 | 0x81 => text.push(' '),
            0x84 => text.push('-'),
            // Hard return and hard page; soft return.
            0x87 | 0xCC | 0xC7 => text.push('\n'),
            0xCF => text.push(' '),
            // A function with its whole length in it: code, kind, length, …, length, code.
            0xD0..=0xEF => {
                let (Some(&kind), Some(length)) = (body.get(at), le16(body, at + 1)) else { continue };
                if length < 4 || body.get(at - 1 + length - 1) != Some(&byte) {
                    continue;
                }
                match byte {
                    _ if deleted => {}
                    // The end of a line: kinds 1 to 3 are soft, the others hard.
                    0xD0 if kind <= 3 => text.push(' '),
                    0xD0 => text.push('\n'),
                    0xE0 => text.push(' '),
                    _ => {}
                }
                at += length - 1;
            }
            0xF0..=0xFE => {
                let length = FIXED[(byte - 0xF0) as usize];
                if body.get(at + length - 2) != Some(&byte) {
                    continue;
                }
                match byte {
                    0xF0 if !deleted => text.extend(wordperfect_char(body[at + 1], body[at])),
                    // The undo marks: kind 0 opens deleted text, kind 1 closes it.
                    0xF1 => deleted = body[at] == 0,
                    _ => {}
                }
                at += length - 1;
            }
            _ => {}
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/import/salvage/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// Bytes without a pattern, the same on every run.
    fn noise(len: usize) -> Vec<u8> {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    const PROSE: &str = "The harbour office opens at seven in the morning and closes when the last ferry has left. \
        Visitors report to the desk on the ground floor, where the duty officer keeps the register of ships. \
        A berth is asked for at least one day before arrival, and the request names the ship and its length.";

    #[test]
    fn only_documents_on_the_list_are_salvaged() {
        let ole = formats::OLE_MAGIC;
        assert_eq!(kind("wps", ole), Some(Kind::Ole));
        assert_eq!(kind("doc", ole), Some(Kind::Ole));
        let wordperfect = b"\xFFWPC\x10\0\0\0\x01\x0A\0\0";
        assert_eq!(kind("wpd", wordperfect), Some(Kind::WordPerfect));
        assert_eq!(kind("doc", wordperfect), Some(Kind::WordPerfect), "by the signature, whatever the name");
        assert_eq!(kind("wpd", b"\xFFWPC\x10\0\0\0\x01\x01\0\0"), None, "a WordPerfect macro is no document");
        assert_eq!(kind("wri", b"\x31\xBE\0\0\0\xAB"), Some(Kind::Write));
        assert_eq!(kind("doc", b"\xDB\xA5\x2D\0"), Some(Kind::Word2));
        // No signature of a document format: not searched, also when it is all text
        // inside (a program, a sound file with lyrics, a tar of text files, a database).
        for head in [&b"\x01\xFE and whatever Works for DOS wrote"[..], b"\x7FELF\x02\x01\x01", b"ID3\x03\0\0", b"SQLite format 3\0", b"\x1F\x8B\x08", b"BM\x36\0", PROSE.as_bytes()] {
            assert_eq!(kind("wps", head), None, "{head:?}");
            assert_eq!(kind("doc", head), None, "{head:?}");
        }
        // Not a document's name: never, whatever is in it.
        for ext in ["xls", "msg", "db", "exe", "bin", "dat", "", "lit", "pdb"] {
            assert_eq!(kind(ext, ole), None, "{ext}");
            assert_eq!(kind(ext, wordperfect), None, "{ext}");
            assert_eq!(kind(ext, PROSE.as_bytes()), None, "{ext}");
        }
        // A document's name on a picture, a program, an archive, a PDF, a Reader book.
        for head in [&b"\xFF\xD8\xFF\xE0"[..], b"\x89PNG\r\n", b"GIF89a", b"MZ\x90\0", b"PK\x03\x04", b"%PDF-1.4", b"ITOLITLS"] {
            assert_eq!(kind("wps", head), None, "{head:?}");
        }
    }

    #[test]
    fn text_is_found_between_what_is_not_text() {
        // 8-bit text with Windows accents, UTF-16 text, the names of fonts and styles, noise.
        let mut bytes = formats::OLE_MAGIC.to_vec();
        bytes.extend(noise(3000));
        bytes.extend(b"Times New Roman\0Arial\0Courier New\0Heading 1\0Default Paragraph Font\0\0\0");
        bytes.extend(b"Notes\rCaf\xE9 Zeezicht serves coffee to crews who wait for the tide.\r");
        bytes.extend(PROSE.as_bytes());
        bytes.extend(b"\r\x01\x02\x03");
        bytes.extend(noise(500));
        bytes.extend("Second part\rThe owner, Zoë, knows every skipper by name – and “most” of the ships.\r".encode_utf16().flat_map(u16::to_le_bytes));
        bytes.extend([0; 40]);
        bytes.extend(b"Normal\0Microsoft Works\0MSWorksWPDoc\0");
        bytes.extend(noise(3000));
        let document = convert(Kind::Ole, "wps", &bytes).unwrap();
        assert_eq!(
            document.markdown,
            format!(
                "Notes\n\nCafé Zeezicht serves coffee to crews who wait for the tide.\n\n{PROSE}\n\nSecond part\n\nThe owner, Zoë, knows every skipper by name – and “most” of the ships.\n"
            )
        );
        assert_eq!(document.fields, [("import", "salvaged".to_string())]);
        assert_eq!(
            document.warnings,
            ["text salvaged from a Works document without a reader for the format: formatting is lost and stray characters are likely"]
        );
    }

    #[test]
    fn files_without_prose_give_no_note() {
        let refused = |kind: Kind, bytes: &[u8]| convert(kind, "wps", bytes).unwrap_err();
        let reason = "Works document: no reader for this format, and too little readable text in it to salvage";
        assert_eq!(refused(Kind::Ole, &noise(200_000)), reason);
        assert_eq!(refused(Kind::Ole, &[0xFF; 50_000]), reason);
        assert_eq!(refused(Kind::Ole, &[]), reason);
        // Names of fonts and styles, and a short line: no sentences.
        let mut names = noise(2000);
        for _ in 0..40 {
            names.extend(b"Times New Roman\0Arial\0Courier New\0Heading 1\0Default Paragraph Font\0Normal\0");
        }
        assert_eq!(refused(Kind::Ole, &names), reason);
        // One sentence in a megabyte of noise is not a document.
        let mut one = noise(1_000_000);
        one.extend(b"The quick brown fox jumps over the lazy dog.\0");
        assert_eq!(refused(Kind::Ole, &one), reason);
        // Text that is no language: base64, hex, a table of numbers.
        let mut coded = formats::OLE_MAGIC.to_vec();
        for _ in 0..50 {
            coded.extend(b"TWFuIGlzIGRpc3Rpbmd1aXNoZWQ sIG5vdCBvbmx5IGJ5 IGhpcyByZWFzb24 sIGJ1dCBieSB0aGlz 0x3F2A 77 81 93 00FF\r\n");
        }
        assert_eq!(refused(Kind::Ole, &coded), reason);
        // Letters without a language: no short words, or words too long.
        let letters: Vec<u8> = noise(60_000).iter().map(|b| b"abcdefghijklmnopqrstuvwxyz   "[(*b % 29) as usize]).collect();
        assert_eq!(refused(Kind::Ole, &[formats::OLE_MAGIC, &letters].concat()), reason);
        // The fixtures that are no documents, should the signature check ever let them through.
        for name in ["picture.wps", "program.wps"] {
            assert_eq!(kind("wps", &fixture(name)), None, "{name}");
        }
    }

    /// A Write or Word for DOS file with `text`; `pages` is 0 for Word for DOS.
    fn write_file(text: &[u8], pages: u16) -> Vec<u8> {
        let mut bytes = vec![0; 128];
        bytes[..2].copy_from_slice(&[0x31, 0xBE]);
        bytes[4..6].copy_from_slice(&[0x00, 0xAB]);
        bytes[14..18].copy_from_slice(&(128 + text.len() as u32).to_le_bytes());
        bytes[96..98].copy_from_slice(&pages.to_le_bytes());
        bytes.extend(text);
        // After the text: formatting, and the names of the fonts.
        bytes.extend(noise(256));
        bytes.extend(b"Arial\0Times New Roman is a font and not a part of the letter at all\0");
        bytes
    }

    #[test]
    fn write_and_word_for_dos_give_the_text_their_header_names() {
        let letter = b"Dear Zo\xEB,\r\nThe caf\xE9 opens at seven and the ferry leaves at nine.\r\nYours, Jan\r\n";
        let document = convert(Kind::Write, "wri", &write_file(letter, 3)).unwrap();
        assert_eq!(document.markdown, "Dear Zoë,\n\nThe café opens at seven and the ferry leaves at nine.\n\nYours, Jan\n");
        // Word for DOS: the same header without a page count, the text in code page 437.
        let letter = b"Dear Zo\x89,\r\nThe caf\x82 opens at seven and the ferry leaves at nine.\r\nYours, Jan\r\n";
        let document = convert(Kind::Write, "doc", &write_file(letter, 0)).unwrap();
        assert_eq!(document.markdown, "Dear Zoë,\n\nThe café opens at seven and the ferry leaves at nine.\n\nYours, Jan\n");
        // A header that points nowhere: the whole file is searched.
        let mut lost = write_file(PROSE.as_bytes(), 3);
        lost[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(convert(Kind::Write, "wri", &lost).unwrap().markdown.starts_with("The harbour office opens"));
        // Too short to be a note where the header says the text is: the names of the
        // fonts behind it are not searched instead.
        assert!(convert(Kind::Write, "wri", &write_file(b"Hello there.\r\n", 3)).is_err());
        // A Word for DOS file whose header points nowhere is still code page 437.
        let mut lost = write_file(&b"De re\x89le zee\x89n zijn ge\x8Bnd op het caf\x82 van Zo\x89 en de pont vertrekt om negen uur van de kade.\r\nDe havenmeester tekent de papieren voor het vertrek van het schip.\r\n".repeat(2), 0);
        lost[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(convert(Kind::Write, "doc", &lost).unwrap().markdown.starts_with("De reële zeeën zijn geïnd op het café van Zoë"));
    }

    #[test]
    fn spaces_in_a_row_are_spaces() {
        // Two spaces are the bytes of a UTF-16 dagger: they must not be read as one.
        let text = |text: &[u8]| convert(Kind::Write, "wri", &write_file(text, 3)).unwrap().markdown;
        assert_eq!(
            text(b"Dear Jan,\r\n    The harbour office opens at seven and the ferry leaves at nine.\r\nYours, Zoe\r\n"),
            "Dear Jan,\n\nThe harbour office opens at seven and the ferry leaves at nine.\n\nYours, Zoe\n"
        );
        assert_eq!(
            text(b"Name            Ship            Berth\r\nThe harbour office opens at seven and the ferry leaves at nine.\r\n"),
            "Name Ship Berth\n\nThe harbour office opens at seven and the ferry leaves at nine.\n"
        );
        assert_eq!(
            text(b"The harbour office opens at seven.    The ferry leaves at nine.            Yours, Zoe\r\n"),
            "The harbour office opens at seven. The ferry leaves at nine. Yours, Zoe\n"
        );
    }

    #[test]
    fn repeated_headers_are_kept_once_and_repeated_text_is_kept() {
        let page = b"Harbour office - annual report\r\nThe ferry was late again on the first day of the month, as it was the month before, and the passengers waited on the quay until the tide had turned.\r\nYes\r\n";
        let document = convert(Kind::Write, "wri", &write_file(&page.repeat(3), 3)).unwrap();
        assert_eq!(document.markdown.matches("Harbour office - annual report").count(), 1);
        assert_eq!(document.markdown.matches("The ferry was late again").count(), 3);
        assert_eq!(document.markdown.matches("Yes\n").count(), 3);
        assert!(document.fields_win, "an import rule does not change the mark");
        // A stray accented letter in front of the text is not part of it.
        let mut file = formats::OLE_MAGIC.to_vec();
        file.extend(b"\0\0\xE1");
        file.extend(PROSE.as_bytes());
        file.push(0);
        assert!(convert(Kind::Ole, "wps", &file).unwrap().markdown.starts_with("The harbour office opens"));
    }

    #[test]
    fn the_code_page_of_8_bit_text_is_told_by_its_accents() {
        let text = |bytes: &[u8]| {
            let mut file = formats::OLE_MAGIC.to_vec();
            file.extend(noise(300));
            file.extend([0, 0]);
            file.extend(bytes);
            file.extend(PROSE.as_bytes());
            file.push(0);
            convert(Kind::Ole, "doc", &file).unwrap().markdown
        };
        assert_eq!(text(b"De co\x94rdinatie van de re\x89le zee\x89n is ge\x8Bnd op het caf\x82.\r").lines().next(), Some("De coördinatie van de reële zeeën is geïnd op het café."));
        assert!(text(b"De co\xF6rdinatie van de re\xEBle zee\xEBn is ge\xEFnd op het caf\xE9.\r").starts_with("De coördinatie van de reële zeeën is geïnd op het café."));
        // Windows quotes and a dash are no DOS letters.
        assert_eq!(text(b"He said \x93don\x92t wait\x94 \x96 and left the harbour at once.\r").lines().next(), Some("He said “don’t wait” – and left the harbour at once."));
    }

    #[test]
    fn wordperfect_codes_are_mapped_or_stepped_over() {
        let file = |major: u8, body: &[u8]| {
            let mut bytes = b"\xFFWPC\x10\0\0\0\x01\x0A".to_vec();
            bytes.extend([major, 0, 0, 0, 0, 0]);
            bytes.extend(body);
            bytes
        };
        // 5.x: a font change (a function with its length), bold on and off, an accented
        // letter, a soft return, a hard hyphen, a soft hyphen, a tab, a hard return.
        let mut body = b"\xD1\x00\x06\x00ab\x06\x00\x00\xD1".to_vec();
        body.extend(b"The \xC3\x0C\xC3caf\xC0\x29\x01\xC0\xC4\x0C\xC4 opens at seven and the long\xA9awaited\x0Dferry leaves at ni\xACne.\x0A");
        body.extend(b"\xC1\x00\x00\x00\x00\x00\x00\x00\xC1Yours, Jan\x0C");
        let document = convert(Kind::WordPerfect, "wpd", &file(0, &body)).unwrap();
        assert_eq!(document.markdown, "The café opens at seven and the long-awaited ferry leaves at nine.\n\nYours, Jan\n");
        // 6.x: spaces are 0x80, the end of a line is a function, a quote is an extended character.
        let mut body = b"\xD4\x1C\x08\x00\x00\x08\x00\xD4".to_vec();
        body.extend(b"The\x80caf\xF0\x29\x01\xF0\x80opens\x80at\x80seven\xD0\x01\x08\x00\x00\x08\x00\xD0and\x80the\x80ferry\x80doesn\xF0\x1C\x04\xF0t\x80wait.\xCC");
        body.extend(b"\xF2\x0C\xF2Yours,\x80Jan\xF3\x0C\xF3\xD0\x04\x08\x00\x00\x08\x00\xD0");
        let document = convert(Kind::WordPerfect, "wpd", &file(2, &body)).unwrap();
        assert_eq!(document.markdown, "The café opens at seven and the ferry doesn't wait.\n\nYours, Jan\n");
        // Deleted text that WordPerfect keeps for undo is not text.
        let body = b"The\x80ferry\x80leaves\x80at\x80nine\x80from\x80the\x80north\x80quay.\xF1\x00\x7F\x02\xF1this\x80was\x80deleted.\xF1\x01\x80\x02\xF1\xCCYours,\x80Jan";
        let document = convert(Kind::WordPerfect, "wpd", &file(2, body)).unwrap();
        assert_eq!(document.markdown, "The ferry leaves at nine from the north quay.\n\nYours, Jan\n");
        // A password: the text is not text.
        let mut locked = file(0, b"\x8A\x91\xF3 scrambled");
        locked[12] = 0x5A;
        assert_eq!(convert(Kind::WordPerfect, "wpd", &locked).unwrap_err(), "password-protected");
        // Functions that are cut off or lie about their length are stray bytes.
        for body in [&b"The caf\xC0"[..], b"\xD1\x00\xFF\xFFab", b"\xD0\x04\x03\x00", b"\xD0\x04\x00\x00\xD0", b"\xF0\x1C", b"\xC0\x29\x01"] {
            for major in [0, 2] {
                let _ = convert(Kind::WordPerfect, "wpd", &file(major, body));
            }
        }
        assert!(convert(Kind::WordPerfect, "wpd", b"\xFFWPC\xFF\xFF\xFF\xFF").is_err(), "a text pointer past the end");
    }

    #[test]
    fn damaged_files_are_survived() {
        for name in ["harbour-office.wps", "harbour-office.wri", "poi-word2.doc", "tika-wordperfect50.wpd", "tika-wordperfect51.wpd", "tika-wordperfect6.wpd"] {
            let bytes = fixture(name);
            let ext = name.rsplit('.').next().unwrap();
            let kind = kind(ext, &bytes).unwrap();
            assert!(convert(kind, ext, &bytes).is_ok(), "{name}");
            for i in 0..60 {
                let _ = convert(kind, ext, &bytes[..bytes.len() * i / 60]);
                let mut bad = bytes.clone();
                let at = (bytes.len() - 1) * i / 60;
                bad[at] ^= 0xA5;
                let _ = convert(kind, ext, &bad);
            }
            // The header: every byte of the first 64 set to its worst.
            for at in 0..64.min(bytes.len()) {
                for value in [0x00, 0x7F, 0xFF] {
                    let mut bad = bytes.clone();
                    bad[at] = value;
                    let _ = convert(kind, ext, &bad);
                }
            }
            // Noise with the right signature.
            let mut garbage = bytes[..8].to_vec();
            garbage.extend(noise(20_000));
            assert!(convert(kind, ext, &garbage).is_err(), "{name}");
        }
    }

    #[test]
    fn words_are_told_from_noise() {
        for word in ["harbour", "The", "NASA", "café", "don't", "long-awaited", "(ferry),", "“quoted”", "of", "Zoë"] {
            assert!(token(word) == Token::Word, "{word}");
        }
        for neutral in ["1979", "12:30", "3/4", "a", "-", "&"] {
            assert!(token(neutral) == Token::Neutral, "{neutral}");
        }
        for noise in ["kQx9#b", "xXyZq", "bcdfg", "a@b.c", "C:\\WINDOWS\\FONTS", "====", "aBcDe", "Wingdings3{}"] {
            assert!(token(noise) == Token::Noise, "{noise}");
        }
    }

    #[test]
    #[ignore = "prints what is salvaged from the files in HUSH_SALVAGE_SAMPLES"]
    fn samples() {
        let folder = std::env::var("HUSH_SALVAGE_SAMPLES").expect("HUSH_SALVAGE_SAMPLES");
        let mut names: Vec<_> = std::fs::read_dir(&folder).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file()).collect();
        names.sort();
        for path in names {
            let bytes = std::fs::read(&path).unwrap();
            let ext = formats::extension(&path);
            let started = std::time::Instant::now();
            let result = kind(&ext, &bytes).map(|kind| (kind, convert(kind, &ext, &bytes)));
            println!("== {} ({} bytes, {:.0?})", path.display(), bytes.len(), started.elapsed());
            match result {
                None => println!("   not salvaged"),
                Some((kind, Err(reason))) => println!("   {kind:?}: {reason}"),
                Some((kind, Ok(document))) => {
                    let text = document.markdown;
                    println!("   {kind:?}: {} chars\n{}\n   …\n{}", text.len(), &text[..text.len().min(700)], &text[text.len().saturating_sub(300)..]);
                }
            }
        }
    }
}
