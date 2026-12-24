//! Images in notes (#323): what a stored image is, read from its bytes, and how a note
//! names one. Nothing here touches the vault or decodes pixels: the webview draws the
//! image, Hush only needs its format, its size on screen and a clean name.
//!
//! A note refers to an image as `![[name.png]]`, Obsidian's embed. The rules for that
//! are in [`embed_name`]; `src/lib/imageEmbed.ts` holds the same rules for the editor.

/// The largest image Hush stores. SQLite holds a whole BLOB in memory while it reads or
/// writes it, and a phone photo is 3 to 8 MB.
pub const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

/// The longest image name, in characters, extension included.
pub const MAX_NAME_CHARS: usize = 200;

/// The formats Hush stores, told apart by the file's first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpeg,
    Png,
    Gif,
    Webp,
}

impl Format {
    /// The format of `bytes`, from their signature. Never from a name or a MIME type:
    /// a renamed PDF or an SVG is none of these.
    pub fn of(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(Self::Webp)
        } else {
            None
        }
    }

    /// As stored in the vault and sent to the page.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        [Self::Jpeg, Self::Png, Self::Gif, Self::Webp].into_iter().find(|f| f.as_str() == text)
    }

    /// The extensions a name of this format may end in, the first being the one given
    /// to a name that has another.
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Jpeg => &["jpg", "jpeg"],
            Self::Png => &["png"],
            Self::Gif => &["gif"],
            Self::Webp => &["webp"],
        }
    }
}

/// Every extension an image embed may end in, lowercase.
const EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "gif", "webp"];

/// Width and height in pixels as the webview shows the image, read from the header.
/// `None` when the header cannot be read; the image is stored all the same.
pub fn dimensions(format: Format, bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = match format {
        Format::Png => png_dimensions(bytes)?,
        Format::Gif => gif_dimensions(bytes)?,
        Format::Webp => webp_dimensions(bytes)?,
        Format::Jpeg => jpeg_dimensions(bytes)?,
    };
    (width > 0 && height > 0).then_some((width, height))
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(3)?)?;
    Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The IHDR chunk comes first: length, `IHDR`, width, height.
fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    (bytes.get(12..16)? == b"IHDR").then_some(())?;
    Some((be32(bytes, 16)?, be32(bytes, 20)?))
}

/// The logical screen size, right after the signature.
fn gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    Some((le16(bytes, 6)?, le16(bytes, 8)?))
}

/// The first chunk after `RIFF....WEBP` says which of the three kinds the file is.
fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        // Extended: canvas width and height minus one, 24 bits each.
        b"VP8X" => Some((le24(bytes, 24)? + 1, le24(bytes, 27)? + 1)),
        // Lossy: a frame tag, the start code, then 14 bits each (the top two are scaling).
        b"VP8 " => {
            (bytes.get(23..26)? == [0x9D, 0x01, 0x2A]).then_some(())?;
            Some((le16(bytes, 26)? & 0x3FFF, le16(bytes, 28)? & 0x3FFF))
        }
        // Lossless: a signature byte, then 14 bits each, minus one.
        b"VP8L" => {
            (*bytes.get(20)? == 0x2F).then_some(())?;
            let bits = le32(bytes, 21)?;
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        _ => None,
    }
}

/// Walks the segments up to the frame header. An EXIF orientation that turns the image
/// a quarter swaps the two: the webview shows it turned.
fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    let mut turned = false;
    // Only the first EXIF segment counts, so a file of a million of them costs nothing.
    let mut exif_seen = false;
    loop {
        // A marker is 0xFF and a code; fill bytes (more 0xFF) may come before the code.
        (*bytes.get(at)? == 0xFF).then_some(())?;
        let mut code = *bytes.get(at.checked_add(1)?)?;
        while code == 0xFF {
            at += 1;
            code = *bytes.get(at.checked_add(1)?)?;
        }
        at += 2;
        match code {
            // Markers without a length: restarts, start of image, TEM.
            0xD0..=0xD8 | 0x01 => continue,
            // End of image, or the scan started before any frame header.
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let length = be16(bytes, at)? as usize;
        (length >= 2).then_some(())?;
        let segment = bytes.get(at.checked_add(2)?..at.checked_add(length)?)?;
        match code {
            // A frame header (every SOF but the three that are not: DHT, JPG, DAC).
            0xC0..=0xCF if !matches!(code, 0xC4 | 0xC8 | 0xCC) => {
                let (height, width) = (be16(segment, 1)?, be16(segment, 3)?);
                return Some(if turned { (height, width) } else { (width, height) });
            }
            0xE1 if !exif_seen && segment.starts_with(b"Exif\0\0") => {
                exif_seen = true;
                turned = exif_orientation(segment).is_some_and(|orientation| (5..=8).contains(&orientation));
            }
            _ => {}
        }
        at += length;
    }
}

/// The most directory entries read in search of the orientation: it is among the first
/// tags a camera writes, and the count in the file is not to be trusted.
const MAX_EXIF_ENTRIES: usize = 64;

/// The orientation tag (0x0112) of the first image directory in an EXIF segment. Stops
/// at the first entry that lies outside the segment.
fn exif_orientation(segment: &[u8]) -> Option<u32> {
    let tiff = segment.strip_prefix(b"Exif\0\0")?;
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| if little { le16(tiff, at) } else { be16(tiff, at) };
    let u32_at = |at: usize| if little { le32(tiff, at) } else { be32(tiff, at) };
    let directory = usize::try_from(u32_at(4)?).ok()?;
    let entries = (u16_at(directory)? as usize).min(MAX_EXIF_ENTRIES);
    // An entry is 12 bytes: tag, type, count, value. The orientation is a SHORT.
    for i in 0..entries {
        let entry = directory.checked_add(2 + i * 12)?;
        if u16_at(entry)? == 0x0112 {
            return u16_at(entry.checked_add(8)?);
        }
    }
    None
}

/// A name without its extension, and the extension without the dot (`""` for none).
fn split_extension(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext),
        _ => (name, ""),
    }
}

/// The last part of a path written with either slash.
fn last_part(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What is trimmed from the ends of a name, here and in `imageEmbed.ts` (`trimName`), so
/// both sides read every embed alike: Unicode white space, and the byte order mark,
/// which JavaScript counts as white space and Rust does not.
fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Spaces and dots, which a name may not start or end with.
fn is_edge(c: char) -> bool {
    is_space(c) || c == '.'
}

/// A character a name may not hold: it would end or change the embed (`]`, `|`, `#`),
/// or it is part of Obsidian's link syntax (`[`, `^`), a path, or not printable.
fn forbidden(c: char) -> bool {
    matches!(c, '[' | ']' | '|' | '#' | '^' | '/' | '\\') || c.is_control()
}

/// `wanted` as a name an image of `format` can be stored under: no path, none of the
/// characters an embed cannot hold, no spaces or dots at the ends, the extension of the
/// real format (`.jpg` and `.jpeg` both stay as given), and at most [`MAX_NAME_CHARS`]
/// characters. A name with nothing left becomes `image`.
pub fn clean_name(wanted: &str, format: Format) -> String {
    let name: String = last_part(wanted).chars().filter(|c| !forbidden(*c)).collect();
    let name = name.trim_matches(is_edge);
    let (stem, ext) = split_extension(name);
    let given = ext.to_lowercase();
    let known = EXTENSIONS.contains(&given.as_str());
    // An extension of another format is replaced; one that is no image extension
    // (`notes.v2`) is part of the name.
    let stem = if known { stem } else { name };
    let ext = if format.extensions().contains(&given.as_str()) { ext } else { format.extensions()[0] };
    let stem = stem.trim_matches(is_edge);
    let stem = if stem.is_empty() { "image" } else { stem };
    let room = MAX_NAME_CHARS - ext.chars().count() - 1;
    let stem: String = stem.chars().take(room).collect();
    format!("{}.{ext}", stem.trim_end_matches(is_edge))
}

/// `name` with ` <n>` before the extension: what a name gets when it is taken.
pub fn numbered_name(name: &str, n: u32) -> String {
    let (stem, ext) = split_extension(name);
    let suffix = format!(" {n}");
    let room = MAX_NAME_CHARS.saturating_sub(ext.chars().count() + 1 + suffix.chars().count());
    let stem: String = stem.chars().take(room).collect();
    format!("{stem}{suffix}.{ext}")
}

/// How names are compared: without regard to case.
pub fn name_key(name: &str) -> String {
    name.to_lowercase()
}

/// The image an embed names, given the text between `![[` and `]]`; `None` when the
/// embed is not an image (an embedded note, a PDF) and stays text.
///
/// A part after `|` or `#` is ignored (`a.png|300`), and so is a folder before the name
/// (`attachments/a.png`, as an imported Obsidian note may have): the last part is the
/// name, and it must end in one of the image extensions, any case. In a table the `|`
/// is written `\|`; that backslash is not part of the name.
pub fn embed_name(inner: &str) -> Option<&str> {
    let target = inner.split(['|', '#']).next().unwrap_or(inner);
    let name = last_part(target.trim_end_matches('\\')).trim_matches(is_space);
    let (stem, ext) = split_extension(name);
    (!stem.trim_matches(is_space).is_empty() && EXTENSIONS.contains(&ext.to_lowercase().as_str())).then_some(name)
}

#[cfg(test)]
pub(crate) mod samples {
    //! A file of each format, 3 by 2 pixels, made by hand. Only the headers are real:
    //! Hush reads no further, and no test draws them.

    pub const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 3, 0, 0, 0, 2, 8, 2,
        0, 0, 0, 0x12, 0x16, 0xf1, 0x4d, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];
    pub const GIF: &[u8] = &[
        b'G', b'I', b'F', b'8', b'9', b'a', 3, 0, 2, 0, 0x80, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x2c, 0, 0, 0, 0, 3, 0, 2, 0,
        0, 2, 3, 0x84, 0x8f, 0x05, 0, 0x3b,
    ];
    /// Lossy WebP: `VP8 ` chunk with the frame tag, start code, 3 by 2.
    pub const WEBP: &[u8] = &[
        b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b' ', 10, 0, 0, 0, 0x30, 0x01, 0x00,
        0x9d, 0x01, 0x2a, 3, 0, 2, 0,
    ];
    /// Baseline JPEG headers only: SOI, APP0, SOF0 for 3 by 2, EOI.
    pub const JPEG: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0xff, 0xc0, 0, 11, 8, 0, 2, 0,
        3, 1, 1, 0x11, 0, 0xff, 0xd9,
    ];

    /// [`JPEG`] with an EXIF segment that gives `orientation`.
    pub fn jpeg_with_orientation(orientation: u16, little: bool) -> Vec<u8> {
        let (u16b, u32b): (fn(u16) -> [u8; 2], fn(u32) -> [u8; 4]) =
            if little { (u16::to_le_bytes, u32::to_le_bytes) } else { (u16::to_be_bytes, u32::to_be_bytes) };
        let mut tiff = Vec::new();
        tiff.extend_from_slice(if little { b"II" } else { b"MM" });
        tiff.extend_from_slice(&u16b(42));
        tiff.extend_from_slice(&u32b(8));
        tiff.extend_from_slice(&u16b(1));
        tiff.extend_from_slice(&u16b(0x0112));
        tiff.extend_from_slice(&u16b(3));
        tiff.extend_from_slice(&u32b(1));
        tiff.extend_from_slice(&u16b(orientation));
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&u32b(0));
        let mut out = vec![0xff, 0xd8, 0xff, 0xe1];
        out.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
        out.extend_from_slice(b"Exif\0\0");
        out.extend_from_slice(&tiff);
        out.extend_from_slice(&JPEG[2..]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;

    #[test]
    fn the_format_comes_from_the_first_bytes() {
        assert_eq!(Format::of(PNG), Some(Format::Png));
        assert_eq!(Format::of(GIF), Some(Format::Gif));
        assert_eq!(Format::of(WEBP), Some(Format::Webp));
        assert_eq!(Format::of(JPEG), Some(Format::Jpeg));
    }

    #[test]
    fn other_files_have_no_format() {
        for bytes in [
            &b"%PDF-1.7\n"[..],
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"<?xml version=\"1.0\"?><svg/>",
            b"BM\x46\0\0\0",
            b"RIFF\x24\0\0\0WAVEfmt ",
            b"II*\0",
            b"",
            b"GIF",
        ] {
            assert_eq!(Format::of(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn each_format_gives_its_width_and_height() {
        for (format, bytes) in [(Format::Png, PNG), (Format::Gif, GIF), (Format::Webp, WEBP), (Format::Jpeg, JPEG)] {
            assert_eq!(dimensions(format, bytes), Some((3, 2)), "{format:?}");
        }
    }

    #[test]
    fn the_other_two_kinds_of_webp_are_read() {
        // Lossless, 3 by 2: 14 bits of width - 1, 14 bits of height - 1.
        let bits: u32 = 2 | 1 << 14;
        let mut lossless = b"RIFF\x12\0\0\0WEBPVP8L\x06\0\0\0\x2f".to_vec();
        lossless.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(dimensions(Format::Webp, &lossless), Some((3, 2)));
        // Extended: flags, three reserved bytes, canvas 300 by 200 minus one.
        let mut extended = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        extended.extend_from_slice(&[0x2b, 0x01, 0x00, 0xc7, 0x00, 0x00]);
        assert_eq!(dimensions(Format::Webp, &extended), Some((300, 200)));
    }

    #[test]
    fn a_jpeg_turned_a_quarter_by_exif_has_width_and_height_swapped() {
        for little in [true, false] {
            for orientation in [1, 2, 3, 4] {
                assert_eq!(dimensions(Format::Jpeg, &jpeg_with_orientation(orientation, little)), Some((3, 2)));
            }
            for orientation in [5, 6, 7, 8] {
                assert_eq!(dimensions(Format::Jpeg, &jpeg_with_orientation(orientation, little)), Some((2, 3)));
            }
        }
    }

    /// A header cut short, or one that lies about a length, gives no size and no panic.
    #[test]
    fn a_damaged_header_gives_no_size() {
        for (format, bytes) in [(Format::Png, PNG), (Format::Gif, GIF), (Format::Webp, WEBP), (Format::Jpeg, JPEG)] {
            for end in 0..bytes.len().min(24) {
                let _ = dimensions(format, &bytes[..end]);
            }
        }
        assert_eq!(dimensions(Format::Png, &PNG[..20]), None);
        assert_eq!(dimensions(Format::Jpeg, &JPEG[..24]), None);
        let exif = jpeg_with_orientation(6, true);
        for end in 0..exif.len() {
            let _ = dimensions(Format::Jpeg, &exif[..end]);
        }
        // A segment length that points past the end, and a directory offset that does.
        assert_eq!(dimensions(Format::Jpeg, &[0xff, 0xd8, 0xff, 0xe0, 0xff, 0xff, 0, 0]), None);
        let mut far = jpeg_with_orientation(6, true);
        far[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(dimensions(Format::Jpeg, &far), Some((3, 2)));
        // A directory that claims more entries than it has ends at the segment's end.
        let mut many = jpeg_with_orientation(6, true);
        many[20..22].copy_from_slice(&u16::MAX.to_le_bytes());
        many[22..24].copy_from_slice(&[0, 0]);
        assert_eq!(dimensions(Format::Jpeg, &many), Some((3, 2)));
        // A size of zero is no size.
        let mut empty = GIF.to_vec();
        empty[6] = 0;
        assert_eq!(dimensions(Format::Gif, &empty), None);
    }

    /// A file made of EXIF segments that each claim 65,535 entries is read in no time:
    /// only the first segment counts, and at most [`MAX_EXIF_ENTRIES`] of its entries.
    #[test]
    fn many_exif_segments_cost_nothing() {
        let mut bytes = vec![0xff, 0xd8];
        let mut segment = b"Exif\0\0II*\0\x08\0\0\0\xff\xff".to_vec();
        segment.resize(6 + 10 + 64 * 12, 0);
        for _ in 0..20_000 {
            bytes.extend_from_slice(&[0xff, 0xe1]);
            bytes.extend_from_slice(&((segment.len() + 2) as u16).to_be_bytes());
            bytes.extend_from_slice(&segment);
        }
        bytes.extend_from_slice(&JPEG[20..]);
        let started = std::time::Instant::now();
        assert_eq!(dimensions(Format::Jpeg, &bytes), Some((3, 2)));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_name_is_cleaned() {
        let cases = [
            ("photo.png", Format::Png, "photo.png"),
            // No path, with either slash.
            ("C:\\Users\\me\\Pictures\\photo.png", Format::Png, "photo.png"),
            ("/home/me/photo.png", Format::Png, "photo.png"),
            // None of the characters an embed cannot hold.
            ("a[b]c|d#e^f.png", Format::Png, "abcdef.png"),
            ("line\nbreak\ttab.png", Format::Png, "linebreaktab.png"),
            // No spaces or dots at the ends.
            ("  .hidden. .png", Format::Png, "hidden.png"),
            ("photo.png. ", Format::Png, "photo.png"),
            // The extension of the real format.
            ("photo.png", Format::Jpeg, "photo.jpg"),
            ("photo", Format::Gif, "photo.gif"),
            ("photo.PNG", Format::Png, "photo.PNG"),
            ("photo.jpeg", Format::Jpeg, "photo.jpeg"),
            ("photo.JPG", Format::Jpeg, "photo.JPG"),
            ("photo.jpg", Format::Webp, "photo.webp"),
            // An ending that is no image extension belongs to the name.
            ("report.v2", Format::Png, "report.v2.png"),
            ("report.pdf", Format::Png, "report.pdf.png"),
            // White space of every kind at the ends goes; an embed would not find it.
            ("\u{a0}shot.png", Format::Png, "shot.png"),
            ("\u{feff}shot\u{3000}.png\u{2028}", Format::Png, "shot.png"),
            // Nothing left.
            ("", Format::Png, "image.png"),
            ("[]", Format::Png, "image.png"),
            (".png", Format::Png, "png.png"),
            ("...", Format::Webp, "image.webp"),
        ];
        for (wanted, format, cleaned) in cases {
            assert_eq!(clean_name(wanted, format), cleaned, "{wanted:?}");
        }
    }

    #[test]
    fn a_name_is_at_most_200_characters() {
        let long = format!("{}.png", "é".repeat(300));
        let cleaned = clean_name(&long, Format::Png);
        assert_eq!(cleaned.chars().count(), 200);
        assert!(cleaned.ends_with(".png"));
        let numbered = numbered_name(&cleaned, 12);
        assert_eq!(numbered.chars().count(), 200);
        assert!(numbered.ends_with(" 12.png"), "{numbered}");
    }

    #[test]
    fn a_taken_name_gets_a_number_before_the_extension() {
        assert_eq!(numbered_name("photo.png", 2), "photo 2.png");
        assert_eq!(numbered_name("Pasted image 20261210125831.png", 3), "Pasted image 20261210125831 3.png");
    }

    #[test]
    fn an_embed_names_an_image_by_its_ending() {
        let cases = [
            ("a.png", Some("a.png")),
            ("Pasted image 20261210125831.png", Some("Pasted image 20261210125831.png")),
            ("photo.JPG", Some("photo.JPG")),
            ("photo.jpeg", Some("photo.jpeg")),
            ("anim.gif", Some("anim.gif")),
            ("pic.webp", Some("pic.webp")),
            // The size and a heading are ignored, and so is a folder.
            ("a.png|300", Some("a.png")),
            ("a.png|300x200", Some("a.png")),
            ("a.png#section", Some("a.png")),
            ("dir/a.png|300", Some("a.png")),
            ("dir\\sub/a.png", Some("a.png")),
            (" a.png ", Some("a.png")),
            // White space of every kind at the ends, as JavaScript trims it too.
            ("\u{a0}a.png\u{3000}", Some("a.png")),
            ("\u{feff}a.png\u{85}", Some("a.png")),
            ("\ta.png\u{2028}", Some("a.png")),
            // In a table the bar is escaped.
            ("a.png\\|300", Some("a.png")),
            ("dir/a.png\\|300", Some("a.png")),
            ("a b.c.png", Some("a b.c.png")),
            // Not images.
            ("Note", None),
            ("file.pdf", None),
            ("drawing.svg", None),
            ("a.png.md", None),
            (".png", None),
            ("dir/.png", None),
            ("", None),
            ("|a.png", None),
        ];
        for (inner, name) in cases {
            assert_eq!(embed_name(inner), name, "{inner:?}");
        }
    }
}
