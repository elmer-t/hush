//! Kindle and Palm e-books: `.mobi`, `.azw`, `.azw3`, `.prc` and `.pdb` are all Palm
//! databases, told apart by the type and creator in their header. Mobipocket books
//! (old and KF8) and PalmDoc texts are read; [`super::book`] makes the notes.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::bytes::Regex as BytesRegex;

use super::book::{Book, Chapter, MAX_CHAPTERS, MAX_HTML_NESTING, chapter_link, cut, nesting, outside_code, single_blank_lines, without_images};
use super::document::Failure;
use super::{Route, clean, formats};

/// The extensions these books go by. The header decides what a file is.
pub const EXTENSIONS: &[&str] = &["mobi", "azw", "azw3", "prc", "pdb"];
/// The header of a Palm database, up to the list of its records.
pub const HEADER_BYTES: usize = 78;
/// The most the text of one book may unpack to.
const MAX_BOOK_BYTES: usize = 64 * 1024 * 1024;
/// The most one text record may unpack to. Writers make records of 4 kB of text.
const MAX_RECORD_BYTES: usize = 1 << 16;
/// The most one phrase of a HUFF/CDIC dictionary may unpack to.
const MAX_PHRASE_BYTES: usize = 1 << 16;
/// The most phrases a HUFF/CDIC dictionary may have. Real ones have some ten thousands.
const MAX_PHRASES: usize = 1 << 20;
/// The most a label on the contents page may be long, in bytes of HTML.
const MAX_LABEL_BYTES: usize = 4096;

/// Whether `rel` has one of the [`EXTENSIONS`].
pub fn has_extension(rel: &std::path::Path) -> bool {
    EXTENSIONS.contains(&formats::extension(rel).as_str())
}

/// What a Palm database is, by the type and creator in its header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Mobipocket, also in a Kindle file.
    Mobi,
    /// PalmDoc: compressed plain text.
    PalmDoc,
    /// An e-book format that is not read, by name.
    Unread(&'static str),
    /// No Palm database, or one that is no book (a program, Microsoft debug symbols).
    Other,
}

/// What the file that starts with `head` is.
pub fn kind(head: &[u8]) -> Kind {
    match head.get(60..68) {
        Some(b"BOOKMOBI") => Kind::Mobi,
        Some(b"TEXtREAd") => Kind::PalmDoc,
        Some(b"PNRdPPrs") => Kind::Unread("eReader book"),
        Some(b"zTXTGPlm") => Kind::Unread("zTXT book"),
        Some(b"DataPlkr") => Kind::Unread("Plucker book"),
        Some(b"TEXtTlDc") => Kind::Unread("TealDoc book"),
        _ => Kind::Other,
    }
}

/// The book in `bytes`, a whole file whose [`kind`] is [`Kind::Mobi`] or
/// [`Kind::PalmDoc`], or why it cannot be read.
#[cfg(test)]
fn read(bytes: &[u8]) -> Result<Book, String> {
    read_counted(bytes, &mut 0).map(|(_, book)| book).map_err(Failure::into_reason)
}

/// [`read`], adding to `unpacked` the bytes of text the book unpacked to, also when
/// it is refused after that. With the book comes what it was read as: plain PalmDoc
/// text, a Mobipocket book or a KF8 book.
pub fn read_counted(bytes: &[u8], unpacked: &mut u64) -> Result<(Route, Book), Failure> {
    let damaged = |what: &str| Failure::Damaged(format!("damaged or not a readable e-book ({what})"));
    let database = Database::open(bytes).ok_or_else(|| damaged("its list of records is cut off"))?;
    let first = database.record(0).ok_or_else(|| damaged("its first record is missing or cut off"))?;
    let header = Header::read(first).ok_or_else(|| damaged("its header is cut off"))?;
    let is_mobi = kind(bytes) == Kind::Mobi;
    if is_mobi && header.encryption != 0 {
        return Err(Failure::Refused("protected (DRM)".into()));
    }
    let text = text(&database, &header, unpacked).map_err(|what| match what {
        Unreadable::TooLarge => Failure::Refused(format!("its text unpacks to more than {} MB", MAX_BOOK_BYTES >> 20)),
        Unreadable::Damaged(what) => damaged(what),
    })?;
    // Unpacked wrongly, or encrypted without saying so: no note of noise.
    let control = text.iter().filter(|b| **b < 0x20 && !matches!(**b, b'\t' | b'\n' | b'\r' | 0x0C)).count();
    if control * 100 > text.len() {
        return Err(damaged("its text does not unpack to text"));
    }
    let name = formats::decode(bytes[..32].split(|b| *b == 0).next().unwrap_or_default().to_vec()).0.replace('_', " ");
    let name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
    if !is_mobi || !header.is_mobi {
        // Plain text, a paragraph per line.
        let text = header.decode(&text).replace("\r\n", "\n");
        let markdown = single_blank_lines(&if text.contains("\n\n") { text } else { text.replace('\n', "\n\n") });
        let fields = name.iter().map(|name| ("book", cut(name))).collect();
        let book = Book { title: name, fields, chapters: vec![Chapter { title: None, markdown }], ..Default::default() };
        return Ok((Route::Palm, book));
    }
    let mut book = metadata(first, &header, name);
    let route = if header.version >= 8 { Route::Kf8 } else { Route::Mobipocket };
    let chapters = if route == Route::Kf8 { kf8_chapters(&database, &text) } else { mobi_chapters(&text) };
    if chapters.len() > MAX_CHAPTERS {
        return Err(Failure::Refused(format!("{} chapters in the book; up to {MAX_CHAPTERS} are read", chapters.len())));
    }
    let mut deep = 0;
    for (title, html) in chapters {
        let html = header.decode(&html);
        let markdown = if nesting(&html) > MAX_HTML_NESTING {
            deep += 1;
            String::new()
        } else {
            tidy(&clean::convert(&html))
        };
        book.chapters.push(Chapter { title, markdown });
    }
    if deep > 0 {
        book.warnings.push(format!("{deep} chapters have tags nested deeper than {MAX_HTML_NESTING} and were left out"));
    }
    Ok((route, book))
}

/// A Palm database: a header, a list of record offsets, and the records.
struct Database<'a> {
    bytes: &'a [u8],
    offsets: Vec<usize>,
}

impl<'a> Database<'a> {
    fn open(bytes: &'a [u8]) -> Option<Self> {
        let count = be16(bytes, 76)? as usize;
        let offsets = (0..count).map(|i| be32(bytes, HEADER_BYTES + 8 * i).map(|o| o as usize)).collect::<Option<Vec<_>>>()?;
        Some(Self { bytes, offsets })
    }

    /// Record `index`: from its offset to the next record's, or to the end of the file.
    fn record(&self, index: usize) -> Option<&'a [u8]> {
        let start = *self.offsets.get(index)?;
        let end = self.offsets.get(index + 1).copied().unwrap_or(self.bytes.len());
        self.bytes.get(start..end)
    }
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// What record 0 says about the text: the PalmDoc header, and behind it the MOBI
/// header when there is one.
struct Header {
    /// 1 none, 2 PalmDoc, 17480 HUFF/CDIC.
    compression: u16,
    text_length: usize,
    text_records: usize,
    encryption: u16,
    is_mobi: bool,
    /// The MOBI header's length; the EXTH records follow it.
    length: usize,
    utf8: bool,
    /// 8 for KF8 (`.azw3`).
    version: u32,
    /// Which kinds of extra bytes end each text record.
    extra_flags: u16,
    huff_record: usize,
    huff_count: usize,
    has_exth: bool,
}

impl Header {
    fn read(record: &[u8]) -> Option<Self> {
        let is_mobi = record.get(16..20) == Some(b"MOBI");
        let length = if is_mobi { be32(record, 20)? as usize } else { 0 };
        let field = |at: usize| if is_mobi { be32(record, at).unwrap_or(0) } else { 0 };
        let version = field(36);
        Some(Self {
            compression: be16(record, 0)?,
            text_length: be32(record, 4)? as usize,
            text_records: be16(record, 8)? as usize,
            encryption: be16(record, 12)?,
            is_mobi,
            length,
            utf8: field(28) == 65001,
            version,
            extra_flags: if length >= 0xE4 && version >= 5 { be16(record, 242).unwrap_or(0) } else { 0 },
            huff_record: field(112) as usize,
            huff_count: field(116) as usize,
            has_exth: field(128) & 0x40 != 0,
        })
    }

    /// The book's bytes as text: UTF-8 when the header says so or the bytes are, else
    /// Windows-1252.
    fn decode(&self, bytes: &[u8]) -> String {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) if self.utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Err(_) => bytes.iter().map(|b| formats::cp1252(*b)).collect(),
        }
    }
}

/// Why the text of a book cannot be had.
enum Unreadable {
    /// More than [`MAX_BOOK_BYTES`].
    TooLarge,
    Damaged(&'static str),
}

/// How the text records are packed.
enum Compression<'a> {
    Stored,
    PalmDoc,
    Huff(Box<Huff<'a>>),
}

/// The text records, unpacked and joined. What they unpack to is added to
/// `unpacked` record by record, so a book that fails halfway has still been counted.
fn text(database: &Database, header: &Header, unpacked: &mut u64) -> Result<Vec<u8>, Unreadable> {
    let mut compression = match header.compression {
        1 => Compression::Stored,
        2 => Compression::PalmDoc,
        17480 => Compression::Huff(Box::new(Huff::load(database, header).ok_or(Unreadable::Damaged("its HUFF/CDIC tables cannot be read"))?)),
        _ => return Err(Unreadable::Damaged("its compression is not known")),
    };
    if header.text_length > MAX_BOOK_BYTES {
        return Err(Unreadable::TooLarge);
    }
    // The header's word is not taken for more than a megabyte up front.
    let mut text = Vec::with_capacity(header.text_length.min(1 << 20));
    for index in 1..=header.text_records {
        let record = database.record(index).ok_or(Unreadable::Damaged("a text record is missing"))?;
        let record = record.get(..record.len().saturating_sub(trailing_bytes(record, header.extra_flags))).unwrap_or_default();
        let limit = (MAX_BOOK_BYTES - text.len()).min(MAX_RECORD_BYTES);
        let before = text.len();
        let done = match &mut compression {
            Compression::Huff(huff) => huff.unpack(record, limit, 0, &mut text),
            Compression::PalmDoc => palmdoc(record, limit, &mut text),
            Compression::Stored => (record.len() <= limit).then(|| text.extend_from_slice(record)),
        };
        *unpacked += (text.len() - before) as u64;
        if done.is_none() {
            let full = text.len() >= MAX_BOOK_BYTES - MAX_RECORD_BYTES;
            return Err(if full { Unreadable::TooLarge } else { Unreadable::Damaged("a text record cannot be unpacked") });
        }
    }
    // A length of 0 is a header that does not say.
    if header.text_length > 0 {
        text.truncate(header.text_length);
    }
    Ok(text)
}

/// How many bytes at the end of a text record are not text: one entry per bit of
/// `flags` above the lowest, each with its size at its end, and for the lowest bit
/// the bytes of a character that runs over into the next record.
fn trailing_bytes(record: &[u8], flags: u16) -> usize {
    let mut extra = 0usize;
    for bit in 1..16 {
        if flags >> bit & 1 == 0 {
            continue;
        }
        // The size, seven bits a byte, read backwards up to the byte with the high bit.
        let (mut size, mut shift, mut at) = (0usize, 0, record.len().saturating_sub(extra));
        while at > 0 {
            at -= 1;
            size |= ((record[at] & 0x7F) as usize) << shift;
            shift += 7;
            if record[at] & 0x80 != 0 || shift >= 28 {
                break;
            }
        }
        extra = extra.saturating_add(size);
    }
    if flags & 1 != 0 {
        let at = record.len().saturating_sub(extra);
        extra = extra.saturating_add(at.checked_sub(1).map_or(0, |last| (record[last] & 3) as usize + 1));
    }
    extra.min(record.len())
}

/// PalmDoc compression (LZ77 with a 2 kB window) of `data` onto `out`, at most
/// `limit` bytes. `None` when the data is damaged or gives more.
fn palmdoc(data: &[u8], limit: usize, out: &mut Vec<u8>) -> Option<()> {
    let start = out.len();
    let mut bytes = data.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            0x00 | 0x09..=0x7F => out.push(byte),
            0x01..=0x08 => out.extend(bytes.by_ref().take(byte as usize)),
            0x80..=0xBF => {
                let pair = ((byte as usize) << 8 | bytes.next()? as usize) & 0x3FFF;
                let (distance, length) = (pair >> 3, (pair & 7) + 3);
                // Back within this record's own text only.
                let from = (out.len() - start).checked_sub(distance).filter(|_| distance > 0)? + start;
                for i in 0..length {
                    out.push(out[from + i]);
                }
            }
            0xC0..=0xFF => out.extend([b' ', byte ^ 0x80]),
        }
        if out.len() - start > limit {
            return None;
        }
    }
    Some(())
}

/// HUFF/CDIC compression, the "high compression" of Mobipocket: a Huffman code whose
/// symbols are phrases, and the phrases are compressed with the same code.
struct Huff<'a> {
    /// By the first byte of a code: its length, whether that is final, and the
    /// largest code of that length.
    by_first_byte: Vec<(u32, bool, u64)>,
    /// By code length, for the codes longer than a byte.
    smallest: [u64; 33],
    largest: [u64; 33],
    phrases: Vec<Phrase<'a>>,
    /// Bytes of unpacked phrases kept, at most [`MAX_BOOK_BYTES`].
    kept: usize,
}

/// A phrase of the dictionary.
enum Phrase<'a> {
    /// Packed, as it stands in the file, where phrases may share their bytes.
    Packed(&'a [u8]),
    /// Plain text in the file.
    Stored(&'a [u8]),
    /// Unpacked once and kept.
    Plain(Vec<u8>),
    /// Being unpacked: a phrase that holds itself is damage.
    Busy,
}

impl<'a> Huff<'a> {
    fn load(database: &Database<'a>, header: &Header) -> Option<Self> {
        let huff = database.record(header.huff_record)?;
        if huff.get(..8)? != b"HUFF\x00\x00\x00\x18" {
            return None;
        }
        let (first, second) = (be32(huff, 8)? as usize, be32(huff, 12)? as usize);
        let by_first_byte = (0..256)
            .map(|i| {
                let value = be32(huff, first + 4 * i)?;
                let (length, last, largest) = (value & 0x1F, value & 0x80 != 0, (value >> 8) as u64);
                (length != 0).then(|| (length, last, ((largest + 1) << (32 - length)) - 1))
            })
            .collect::<Option<Vec<_>>>()?;
        let (mut smallest, mut largest) = ([0u64; 33], [u64::MAX >> 32; 33]);
        for length in 1..=32usize {
            smallest[length] = (be32(huff, second + 8 * (length - 1))? as u64) << (32 - length);
            largest[length] = ((be32(huff, second + 8 * (length - 1) + 4)? as u64 + 1) << (32 - length)) - 1;
        }
        let mut phrases = Vec::new();
        for index in 1..header.huff_count.min(1024) {
            let cdic = database.record(header.huff_record + index)?;
            if cdic.get(..8)? != b"CDIC\x00\x00\x00\x10" {
                return None;
            }
            let (total, bits) = (be32(cdic, 8)? as usize, be32(cdic, 12)?);
            let count = (1usize << bits.min(16)).min(total.saturating_sub(phrases.len()));
            if phrases.len() + count > MAX_PHRASES {
                return None;
            }
            for i in 0..count {
                let at = 16 + be16(cdic, 16 + 2 * i)? as usize;
                let length = be16(cdic, at)?;
                let phrase = cdic.get(at + 2..at + 2 + (length & 0x7FFF) as usize)?;
                // The high bit says the phrase is plain text as it stands.
                phrases.push(if length & 0x8000 != 0 { Phrase::Stored(phrase) } else { Phrase::Packed(phrase) });
            }
        }
        Some(Self { by_first_byte, smallest, largest, phrases, kept: 0 })
    }

    /// Unpacks `data` onto `out`, at most `limit` bytes. `None` when the data is
    /// damaged, gives more, or its phrases are nested deeper than `depth` allows.
    fn unpack(&mut self, data: &[u8], limit: usize, depth: usize, out: &mut Vec<u8>) -> Option<()> {
        if depth > 32 {
            return None;
        }
        let start = out.len();
        let mut bits_left = data.len() as i64 * 8;
        // 64 bits at `at`, with zeros past the end.
        let window = |at: usize| (0..8).fold(0u64, |x, i| x << 8 | data.get(at + i).copied().unwrap_or(0) as u64);
        let (mut at, mut x, mut n) = (0usize, window(0), 32i32);
        loop {
            if n <= 0 {
                at += 4;
                x = window(at);
                n += 32;
            }
            let code = (x >> n) & 0xFFFF_FFFF;
            let (mut length, last, mut largest) = *self.by_first_byte.get((code >> 24) as usize)?;
            if !last {
                while code < *self.smallest.get(length as usize)? {
                    length += 1;
                }
                largest = *self.largest.get(length as usize)?;
            }
            n -= length as i32;
            bits_left -= length as i64;
            if bits_left < 0 {
                return Some(());
            }
            let index = (largest.checked_sub(code)? >> (32 - length)) as usize;
            match std::mem::replace(self.phrases.get_mut(index)?, Phrase::Busy) {
                Phrase::Busy => return None,
                Phrase::Stored(phrase) => {
                    out.extend_from_slice(phrase);
                    *self.phrases.get_mut(index)? = Phrase::Stored(phrase);
                }
                Phrase::Plain(phrase) => {
                    out.extend_from_slice(&phrase);
                    *self.phrases.get_mut(index)? = Phrase::Plain(phrase);
                }
                Phrase::Packed(packed) => {
                    let mut plain = Vec::new();
                    self.unpack(packed, MAX_PHRASE_BYTES, depth + 1, &mut plain)?;
                    out.extend_from_slice(&plain);
                    // Kept for the next time, while there is room: else unpacked again.
                    *self.phrases.get_mut(index)? = if self.kept + plain.len() <= MAX_BOOK_BYTES {
                        self.kept += plain.len();
                        Phrase::Plain(plain)
                    } else {
                        Phrase::Packed(packed)
                    };
                }
            }
            if out.len() - start > limit {
                return None;
            }
        }
    }
}

/// Title, author and the other fields of the EXTH records, as a book without chapters.
fn metadata(record: &[u8], header: &Header, name: Option<String>) -> Book {
    let mut found: HashMap<u32, Vec<String>> = HashMap::new();
    let exth = 16 + header.length;
    if header.has_exth && record.get(exth..exth + 4) == Some(b"EXTH") {
        let mut at = exth + 12;
        for _ in 0..be32(record, exth + 8).unwrap_or(0).min(1000) {
            let (Some(kind), Some(length)) = (be32(record, at), be32(record, at + 4)) else { break };
            let Some(value) = record.get(at + 8..at + (length as usize).max(8)) else { break };
            let value = header.decode(value).split_whitespace().collect::<Vec<_>>().join(" ");
            if !value.is_empty() {
                found.entry(kind).or_default().push(value);
            }
            at += (length as usize).max(8);
        }
    }
    let full_name = || {
        let (at, length) = (be32(record, 84)? as usize, be32(record, 88)? as usize);
        Some(header.decode(record.get(at..at.checked_add(length)?)?).trim().to_string()).filter(|n| !n.is_empty())
    };
    let mut values = |kind: u32| found.remove(&kind).unwrap_or_default();
    let title = values(503).into_iter().next().or_else(full_name).or(name).map(|t| cut(&t));
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut add = |key: &'static str, values: Vec<String>, between: &str| {
        if !values.is_empty() {
            fields.push((key, cut(&values.join(between))));
        }
    };
    add("book", title.clone().into_iter().collect(), "");
    add("author", values(100), ", ");
    add("publisher", values(101), ", ");
    add("language", values(524), ", ");
    add("published", values(106).into_iter().take(1).collect(), "");
    add("identifier", values(104).into_iter().take(1).collect(), "");
    add("subject", values(105), "; ");
    add("description", values(103).into_iter().take(1).collect(), "");
    add("rights", values(109).into_iter().take(1).collect(), "");
    Book { title, fields, ..Default::default() }
}

static PAGE_BREAK: LazyLock<BytesRegex> = LazyLock::new(|| BytesRegex::new(r"(?i)<mbp:pagebreak").unwrap());
static FILEPOS: LazyLock<BytesRegex> = LazyLock::new(|| BytesRegex::new(r#"(?i)\bfilepos\s*=\s*["']?(\d{1,12})["']?"#).unwrap());
static REFERENCE: LazyLock<BytesRegex> = LazyLock::new(|| BytesRegex::new(r"(?is)<reference\b[^>]*>").unwrap());
static TOC_TYPE: LazyLock<BytesRegex> = LazyLock::new(|| BytesRegex::new(r#"(?i)\btype\s*=\s*["']?toc\b"#).unwrap());
static TOC_ENTRY: LazyLock<BytesRegex> =
    LazyLock::new(|| BytesRegex::new(r#"(?is)<a\b[^>]*?\bfilepos\s*=\s*["']?(\d{1,12})[^>]*>(.*?)</a>"#).unwrap());
static HTML_START: LazyLock<BytesRegex> = LazyLock::new(|| BytesRegex::new(r"(?i)<html\b").unwrap());

/// The chapters of an old Mobipocket book: one HTML file, cut at its page breaks.
/// A link is a byte position in the file (`filepos`), written here as a link to the
/// chapter that holds it. The titles come from the book's own contents page.
fn mobi_chapters(text: &[u8]) -> Vec<(Option<String>, Vec<u8>)> {
    let mut starts = vec![0];
    starts.extend(PAGE_BREAK.find_iter(text).map(|found| found.start()).filter(|at| *at > 0));
    let chapter_at = |position: usize| starts.partition_point(|start| *start <= position).saturating_sub(1);
    let position = |digits: &[u8]| std::str::from_utf8(digits).ok()?.parse::<usize>().ok().filter(|p| *p < text.len());
    let pieces: Vec<&[u8]> =
        starts.iter().enumerate().map(|(i, start)| &text[*start..starts.get(i + 1).copied().unwrap_or(text.len())]).collect();

    let contents = REFERENCE
        .find_iter(text)
        .filter(|tag| TOC_TYPE.is_match(tag.as_bytes()))
        .find_map(|tag| position(&FILEPOS.captures(tag.as_bytes())?[1]))
        .map(chapter_at);
    let mut titles: HashMap<usize, String> = HashMap::new();
    for entry in contents.map(|c| TOC_ENTRY.captures_iter(pieces[c])).into_iter().flatten() {
        let Some(target) = position(&entry[1]).map(chapter_at) else { continue };
        // The converter recurses per level of tags, and a label is a few words.
        let label = String::from_utf8_lossy(&entry[2]);
        if label.len() > MAX_LABEL_BYTES || nesting(&label) > MAX_HTML_NESTING {
            continue;
        }
        let label = clean::convert(&label).split_whitespace().collect::<Vec<_>>().join(" ");
        if !label.is_empty() && Some(target) != contents {
            titles.entry(target).or_insert(label);
        }
    }
    pieces
        .iter()
        .enumerate()
        .map(|(i, piece)| {
            let html = FILEPOS.replace_all(piece, |found: &regex::bytes::Captures| match position(&found[1]) {
                Some(target) => format!("href=\"{}\"", chapter_link(chapter_at(target))).into_bytes(),
                None => Vec::new(),
            });
            (titles.remove(&i), html.into_owned())
        })
        .collect()
}

/// The chapters of a KF8 book (`.azw3`): the first flow of its text is its XHTML
/// files one after the other, each a skeleton followed by the pieces that belong in
/// it. The pieces are read where they stand, after their skeleton, which keeps the
/// text in order. Links between the files (`kindle:pos:…`) are not resolved.
fn kf8_chapters(database: &Database, text: &[u8]) -> Vec<(Option<String>, Vec<u8>)> {
    // The flows: the text first, then styles.
    let flows = be32(database.record(0).unwrap_or_default(), 192).and_then(|index| database.record(index as usize));
    let end = flows
        .filter(|record| record.get(..4) == Some(b"FDST"))
        .and_then(|record| be32(record, be32(record, 4)? as usize + 4))
        .map_or(text.len(), |end| (end as usize).min(text.len()));
    let text = &text[..end];
    let mut starts: Vec<usize> = HTML_START.find_iter(text).map(|found| found.start()).collect();
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    starts
        .iter()
        .enumerate()
        .map(|(i, start)| (None, text[*start..starts.get(i + 1).copied().unwrap_or(text.len())].to_vec()))
        .collect()
}

static KINDLE_LINK: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\[((?:[^\[\]]|\[[^\[\]]*\])*)\]\(kindle:[^()\s]*\)").unwrap());

/// A chapter's Markdown without its images and without links that only a Kindle follows.
fn tidy(markdown: &str) -> String {
    outside_code(markdown, |text| single_blank_lines(&KINDLE_LINK.replace_all(&without_images(text), "$1")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Palm database of `records` with the type and creator `kind`.
    fn database(kind: &[u8; 8], records: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = vec![0; HEADER_BYTES];
        bytes[..9].copy_from_slice(b"Test_Book");
        bytes[60..68].copy_from_slice(kind);
        bytes[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        let mut at = HEADER_BYTES + 8 * records.len() + 2;
        for record in records {
            bytes.extend((at as u32).to_be_bytes());
            bytes.extend([0; 4]);
            at += record.len();
        }
        bytes.extend([0; 2]);
        records.iter().for_each(|r| bytes.extend(r));
        bytes
    }

    /// Record 0 of a Mobipocket book: both headers, without EXTH records.
    fn header(compression: u16, text: &[Vec<u8>], encoding: u32, set: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
        let mut record = vec![0; 16 + 232];
        record[..2].copy_from_slice(&compression.to_be_bytes());
        record[4..8].copy_from_slice(&u32::MAX.to_be_bytes()[..4]);
        record[4..8].copy_from_slice(&(60_000_000u32).to_be_bytes());
        record[8..10].copy_from_slice(&(text.len() as u16).to_be_bytes());
        record[16..20].copy_from_slice(b"MOBI");
        record[20..24].copy_from_slice(&232u32.to_be_bytes());
        record[28..32].copy_from_slice(&encoding.to_be_bytes());
        record[36..40].copy_from_slice(&6u32.to_be_bytes());
        set(&mut record);
        record
    }

    fn mobi(compression: u16, text: &[&[u8]], encoding: u32, set: impl Fn(&mut Vec<u8>), more: &[Vec<u8>]) -> Vec<u8> {
        let text: Vec<Vec<u8>> = text.iter().map(|t| t.to_vec()).collect();
        let mut records = vec![header(compression, &text, encoding, set)];
        records.extend(text);
        records.extend(more.iter().cloned());
        database(b"BOOKMOBI", &records)
    }

    fn chapters(book: &Book) -> Vec<(Option<&str>, &str)> {
        book.chapters.iter().map(|c| (c.title.as_deref(), c.markdown.as_str())).collect()
    }

    #[test]
    fn the_header_says_what_a_file_is() {
        assert_eq!(kind(&database(b"BOOKMOBI", &[])), Kind::Mobi);
        assert_eq!(kind(&database(b"TEXtREAd", &[])), Kind::PalmDoc);
        assert_eq!(kind(&database(b"PNRdPPrs", &[])), Kind::Unread("eReader book"));
        assert_eq!(kind(&database(b"applTEST", &[])), Kind::Other);
        assert_eq!(kind(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0 and the rest of a file of debug symbols, long enough"), Kind::Other);
        assert_eq!(kind(b"short"), Kind::Other);
    }

    #[test]
    fn a_book_is_cut_at_its_page_breaks_and_named_by_its_contents_page() {
        let one = b"<html><head><guide><reference type=\"toc\" title=\"Contents\" filepos=0000000300 /></guide></head><body><p>One. See <a filepos=0000000200>two</a> and <a filepos=9999999999>nowhere</a>.</p>".to_vec();
        let mut text = one;
        text.resize(190, b' ');
        text.extend(b"<mbp:pagebreak/><p>Two. Caf\xE9.</p>");
        text.resize(290, b' ');
        text.extend(b"<mbp:pagebreak/><p><a filepos=0000000000>The <i>First</i></a><br/><a filepos=200>The Second</a><br/><a filepos=300>Contents</a></p></body></html>");
        // In two records, each ending in two extra bytes that say so.
        let (first, second) = text.split_at(100);
        let (first, second) = ([first, &[0x55, 0x82]].concat(), [second, &[0x55, 0x82]].concat());
        let second = second.as_slice();
        let bytes = mobi(1, &[&first, second], 1252, |r| r[242..244].copy_from_slice(&2u16.to_be_bytes()), &[]);
        let book = read(&bytes).unwrap();
        assert_eq!(
            chapters(&book),
            [
                (Some("The *First*"), "One. See [two](chapter:1) and nowhere."),
                (Some("The Second"), "Two. Caf\u{e9}."),
                (None, "[The *First*](chapter:0)  \n[The Second](chapter:1)  \n[Contents](chapter:2)"),
            ]
        );
        assert_eq!(book.title.as_deref(), Some("Test Book"), "the database's name when the book gives none");
    }

    #[test]
    fn palmdoc_compression_is_undone() {
        let unpack = |data: &[u8]| {
            let mut out = Vec::new();
            palmdoc(data, 100, &mut out).map(|_| out)
        };
        // Literals, a run of raw bytes, a space and a letter in one byte, a copy from 3 back.
        assert_eq!(unpack(b"abc\x02\xFF\xFE\xE1").unwrap(), b"abc\xFF\xFE a");
        assert_eq!(unpack(&[b'a', b'b', b'c', 0x80, 0x18 | 2]).unwrap(), b"abcabcab");
        // Overlapping: one letter repeated.
        assert_eq!(unpack(&[b'x', 0x80, 0x08 | 7]).unwrap(), b"xxxxxxxxxxx");
        assert!(unpack(&[b'a', 0x80, 0x18]).is_none(), "a copy from before the start");
        assert!(unpack(&[b'a', 0x80]).is_none(), "cut off");
        assert!(unpack(&[b'x'; 101]).is_none(), "more than the limit");
        let whole = mobi(2, &[&[b'<', b'p', b'>', b'a', b'b', b'c', 0x80, 0x18 | 2]], 65001, |_| {}, &[]);
        assert_eq!(read(&whole).unwrap().chapters[0].markdown, "abcabcab");
    }

    /// A HUFF record whose every code is one byte, and a CDIC record in which byte
    /// `b` stands for itself, except 1, which stands for the packed phrase "ab".
    fn huff_tables() -> Vec<Vec<u8>> {
        let mut huff = b"HUFF\x00\x00\x00\x18".to_vec();
        huff.extend(24u32.to_be_bytes());
        huff.extend((24u32 + 1024).to_be_bytes());
        huff.resize(24, 0);
        (0..256).for_each(|_| huff.extend((255u32 << 8 | 0x80 | 8).to_be_bytes()));
        huff.extend([0; 256]);
        let mut cdic = b"CDIC\x00\x00\x00\x10".to_vec();
        cdic.extend(256u32.to_be_bytes());
        cdic.extend(8u32.to_be_bytes());
        let (mut offsets, mut phrases) = (Vec::new(), Vec::new());
        for index in 0..256u32 {
            let byte = (255 - index) as u8;
            offsets.extend((512 + phrases.len() as u16).to_be_bytes());
            if byte == 1 {
                phrases.extend(2u16.to_be_bytes());
                phrases.extend(b"ab");
            } else {
                phrases.extend((1u16 | 0x8000).to_be_bytes());
                phrases.push(byte);
            }
        }
        cdic.extend(offsets);
        cdic.extend(phrases);
        vec![huff, cdic]
    }

    #[test]
    fn huff_cdic_compression_is_undone() {
        let set = |record: &mut Vec<u8>| {
            record[112..116].copy_from_slice(&2u32.to_be_bytes());
            record[116..120].copy_from_slice(&2u32.to_be_bytes());
        };
        let book = read(&mobi(17480, &[b"<p>x\x01y</p>"], 65001, set, &huff_tables())).unwrap();
        assert_eq!(book.chapters[0].markdown, "xaby");
        // A phrase that holds itself, tables that are cut off or missing: refused.
        let mut own = huff_tables();
        let at = own[1].windows(4).position(|w| w == b"\x00\x02ab").unwrap() + 2;
        own[1][at] = 1;
        let reason = |bytes: &[u8]| read(bytes).map(|b| b.chapters.len()).unwrap_err();
        assert_eq!(reason(&mobi(17480, &[b"x\x01y"], 65001, set, &own)), "damaged or not a readable e-book (a text record cannot be unpacked)");
        let mut cut = huff_tables();
        cut[1].truncate(600);
        let tables = "damaged or not a readable e-book (its HUFF/CDIC tables cannot be read)";
        assert_eq!(reason(&mobi(17480, &[b"xy"], 65001, set, &cut)), tables);
        assert_eq!(reason(&mobi(17480, &[b"xy"], 65001, set, &[])), tables);
        assert_eq!(reason(&mobi(9, &[b"xy"], 65001, |_| {}, &[])), "damaged or not a readable e-book (its compression is not known)");
    }

    #[test]
    fn books_that_are_protected_or_are_noise_are_refused() {
        let protected = mobi(1, &[b"<p>text</p>"], 65001, |r| r[12..14].copy_from_slice(&2u16.to_be_bytes()), &[]);
        assert_eq!(read(&protected).map(|b| b.chapters.len()), Err("protected (DRM)".into()));
        let noise: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 256) as u8).collect();
        assert_eq!(
            read(&mobi(1, &[&noise], 65001, |_| {}, &[])).map(|b| b.chapters.len()),
            Err("damaged or not a readable e-book (its text does not unpack to text)".into())
        );
        let missing = mobi(1, &[b"<p>text</p>"], 65001, |r| r[8..10].copy_from_slice(&5u16.to_be_bytes()), &[]);
        assert_eq!(read(&missing).map(|b| b.chapters.len()), Err("damaged or not a readable e-book (a text record is missing)".into()));
        // Only a book that could not be parsed may be text with a wrong name.
        assert!(matches!(read_counted(&protected, &mut 0), Err(Failure::Refused(_))));
        assert!(matches!(read_counted(&missing, &mut 0), Err(Failure::Damaged(_))));
        assert!(matches!(read_counted(b"short", &mut 0), Err(Failure::Damaged(_))));
    }

    #[test]
    fn crafted_books_cost_little_and_are_refused() {
        let set = |record: &mut Vec<u8>| {
            record[112..116].copy_from_slice(&2u32.to_be_bytes());
            record[116..120].copy_from_slice(&4u32.to_be_bytes());
        };
        // A dictionary of 65,536 phrases of 32 kB each that are all the same bytes of the
        // file: 2 GB when each is copied.
        let mut cdic = b"CDIC\x00\x00\x00\x10".to_vec();
        cdic.extend(u32::MAX.to_be_bytes());
        cdic.extend(16u32.to_be_bytes());
        cdic.extend([0x7F, 0xFF].repeat(1 << 16));
        let mut tables = vec![huff_tables().remove(0)];
        tables.extend([cdic.clone(), cdic.clone(), cdic.clone()]);
        // Whatever it gives, it gives it without holding the phrases 65,536 times.
        let _ = read(&mobi(17480, &[b"<p>xy</p>"], 65001, set, &tables));
        // More phrases than any real dictionary has.
        let many = |record: &mut Vec<u8>| {
            record[112..116].copy_from_slice(&2u32.to_be_bytes());
            record[116..120].copy_from_slice(&18u32.to_be_bytes());
        };
        let mut tables = vec![huff_tables().remove(0)];
        tables.extend(std::iter::repeat_n(cdic, 17));
        let reason = |bytes: &[u8]| read(bytes).map(|b| b.chapters.len()).unwrap_err();
        assert_eq!(reason(&mobi(17480, &[b"xy"], 65001, many, &tables)), "damaged or not a readable e-book (its HUFF/CDIC tables cannot be read)");

        // A label on the contents page with tags 2,000 deep is no title; the book is read.
        let mut deep = b"<html><head><guide><reference type=\"toc\" filepos=0000000000 /></guide></head><body><a filepos=0000000001>".to_vec();
        deep.extend(b"<b>".repeat(2000));
        deep.extend(b"x</a><p>Text.</p></body></html>");
        let book = read(&mobi(1, &[&deep], 65001, |_| {}, &[])).unwrap();
        assert_eq!(book.chapters[0].title, None);

        // More page breaks than a book has chapters.
        let breaks = b"<mbp:pagebreak/>x".repeat(MAX_CHAPTERS + 1);
        let records: Vec<&[u8]> = breaks.chunks(4096).collect();
        assert_eq!(reason(&mobi(1, &records, 65001, |_| {}, &[])), format!("{} chapters in the book; up to 10000 are read", MAX_CHAPTERS + 1));

        // A text length of 0 in the header cuts nothing off.
        let unsaid = mobi(1, &[b"<p>Hello there.</p>"], 65001, |r| r[4..8].copy_from_slice(&0u32.to_be_bytes()), &[]);
        assert_eq!(read(&unsaid).unwrap().chapters[0].markdown, "Hello there.");

        // What was unpacked is counted, also when the book is refused after it.
        let noise: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 256) as u8).collect();
        let mut unpacked = 0;
        assert!(read_counted(&mobi(1, &[&noise], 65001, |_| {}, &[]), &mut unpacked).is_err());
        assert_eq!(unpacked, 4096);
    }

    #[test]
    fn a_palmdoc_text_is_one_chapter_of_paragraphs() {
        let mut record = vec![0; 16];
        record[..2].copy_from_slice(&1u16.to_be_bytes());
        record[4..8].copy_from_slice(&1000u32.to_be_bytes());
        record[8..10].copy_from_slice(&1u16.to_be_bytes());
        // Bytes 12 to 16 are a reading position here, not an encryption type.
        record[12..16].copy_from_slice(&77u32.to_be_bytes());
        let book = read(&database(b"TEXtREAd", &[record, b"First line.\nSecond, caf\xE9.".to_vec()])).unwrap();
        assert_eq!(chapters(&book), [(None, "First line.\n\nSecond, caf\u{e9}.")]);
        assert_eq!(book.fields, [("book", "Test Book".to_string())]);
    }

    #[test]
    fn extra_bytes_at_the_end_of_a_record_are_measured() {
        assert_eq!(trailing_bytes(b"text", 0), 0);
        // One entry of 3 bytes (its size, 0x83, included).
        assert_eq!(trailing_bytes(b"text\x01\x02\x83", 2), 3);
        // Then the bytes of a cut-off character: the low two bits of the last text byte, plus one.
        assert_eq!(trailing_bytes(b"text\xE2\x82\x02\x01\x02\x83", 3), 6);
        assert_eq!(trailing_bytes(b"\xFF", 0xFFFF), 1, "never more than the record");
        assert_eq!(trailing_bytes(b"", 3), 0);
    }

    #[test]
    fn damaged_books_are_survived() {
        for name in ["harbour.mobi", "harbour.azw3", "harbour-palmdoc.pdb"] {
            let bytes = std::fs::read(format!("{}/tests/fixtures/import/kindle/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            assert!(read(&bytes).is_ok(), "{name}");
            for end in (0..bytes.len()).step_by(13) {
                let _ = read(&bytes[..end]);
            }
            for at in 0..bytes.len().min(400) {
                for flip in [0x01, 0x80, 0xFF] {
                    let mut bad = bytes.clone();
                    bad[at] ^= flip;
                    let _ = read(&bad);
                }
            }
            for at in (400..bytes.len()).step_by(23) {
                let mut bad = bytes.clone();
                bad[at] ^= 0x5A;
                let _ = read(&bad);
            }
        }
        let tables = huff_tables();
        for at in (0..tables[0].len()).step_by(3) {
            let mut bad = tables.clone();
            bad[0][at] ^= 0xFF;
            let set = |record: &mut Vec<u8>| {
                record[112..116].copy_from_slice(&2u32.to_be_bytes());
                record[116..120].copy_from_slice(&2u32.to_be_bytes());
            };
            let _ = read(&mobi(17480, &[b"<p>x\x01y and some more text</p>"], 65001, set, &bad));
        }
    }
}
