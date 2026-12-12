//! EPUB books: a zip of XHTML chapters, a package file that lists them in reading
//! order, and a table of contents. Each chapter goes through the HTML converter;
//! [`super::book`] makes the notes.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::sync::LazyLock;

use regex::Regex;

use super::book::{Book, Chapter, chapter_link};
use super::xml::{self, Element};
use super::zipfile::{self, Archive};
use super::{clean, formats};

const CONTAINER: &str = "META-INF/container.xml";
/// Spine items read. A spine may name the same file again and again.
const MAX_CHAPTERS: usize = 10_000;
/// The most one chapter file may unpack to.
const MAX_CHAPTER_BYTES: u64 = 32 * 1024 * 1024;
/// Encryption that only hides the embedded fonts: the text is readable.
const FONT_OBFUSCATION: &[&str] = &["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];

/// Whether this zip is an EPUB: it has the container file that points at the package.
pub fn is_epub(zip: &Archive<impl Read + Seek>) -> bool {
    zip.has(CONTAINER)
}

/// The book in `zip`, or why it cannot be read. `budget` is what may still be
/// unpacked, and is brought down by what was.
pub fn read(zip: &mut Archive<impl Read + Seek>, budget: &mut u64) -> Result<Book, String> {
    if is_protected(zip) {
        return Err("protected (DRM)".into());
    }
    let damaged = |what: &str| format!("damaged or not an EPUB book ({what})");
    let container = xml::read_part(zip, CONTAINER)?.ok_or_else(|| damaged("no container file"))?;
    let package_path = all(&container, "rootfile")
        .iter()
        .find_map(|r| r.attr("full-path"))
        .map(decode_href)
        .ok_or_else(|| damaged("the container names no package file"))?;
    let package = xml::read_part(zip, &package_path)?.ok_or_else(|| damaged("the package file is missing"))?;

    // The files of the book by their id in the package.
    let items: HashMap<&str, Item> = all(&package, "item")
        .into_iter()
        .filter_map(|item| {
            let item = Item {
                id: item.attr("id")?,
                path: resolve(&package_path, item.attr("href")?),
                media_type: item.attr("media-type").unwrap_or_default(),
                properties: item.attr("properties").unwrap_or_default(),
            };
            Some((item.id, item))
        })
        .collect();
    let spine = first(&package, "spine").ok_or_else(|| damaged("the package has no reading order"))?;
    let reading_order: Vec<&Item> = all(spine, "itemref")
        .iter()
        .filter_map(|r| items.get(r.attr("idref")?))
        // The EPUB 3 table of contents is a page of links, not a chapter.
        .filter(|item| item.is_text() && !item.is_nav())
        .collect();
    if reading_order.len() > MAX_CHAPTERS {
        return Err(format!("{} chapters in the book; up to {MAX_CHAPTERS} are read", reading_order.len()));
    }
    let index_of: HashMap<&str, usize> = reading_order.iter().enumerate().rev().map(|(i, item)| (item.path.as_str(), i)).collect();
    let titles = contents(zip, &items, spine);

    let mut book = Book { chapters: Vec::with_capacity(reading_order.len()), ..metadata(&package) };
    let mut unread = 0;
    for item in &reading_order {
        let limit = MAX_CHAPTER_BYTES.min(*budget);
        let html = match zip.read(&item.path, limit) {
            Ok(bytes) => {
                *budget -= bytes.len() as u64;
                formats::decode(bytes).0
            }
            Err(zipfile::Error::TooLarge { .. }) if *budget < MAX_CHAPTER_BYTES => {
                return Err(format!("unpacks to more than {} MB", super::archive::MAX_UNPACKED_BYTES >> 20));
            }
            Err(e) => {
                unread += 1;
                if unread == 1 {
                    book.warnings.push(format!("a chapter could not be read and was left out: {e}"));
                }
                // An empty chapter keeps the numbering of the others.
                String::new()
            }
        };
        let markdown = links(&clean::convert(&html), &item.path, &index_of);
        book.chapters.push(Chapter { title: titles.get(item.path.as_str()).cloned(), markdown });
    }
    if unread > 1 {
        book.warnings.push(format!("{unread} chapters could not be read and were left out"));
    }
    if unread > 0 && unread == reading_order.len() {
        return Err(damaged("no chapter could be read"));
    }
    Ok(book)
}

/// One file of the book, as the package lists it.
struct Item<'a> {
    id: &'a str,
    /// Its name in the zip.
    path: String,
    media_type: &'a str,
    properties: &'a str,
}

impl Item<'_> {
    fn is_text(&self) -> bool {
        self.media_type.contains("html") || matches!(extension(&self.path), "xhtml" | "html" | "htm" | "xml")
    }

    fn is_nav(&self) -> bool {
        self.properties.split_whitespace().any(|p| p == "nav")
    }
}

fn extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, ext)| ext)
}

/// DRM: a rights file (Adobe, Apple), or an encryption list that covers more than
/// the embedded fonts. A list that cannot be read counts as covering the text: an
/// encrypted chapter would otherwise become a note of noise.
fn is_protected(zip: &mut Archive<impl Read + Seek>) -> bool {
    if zip.has("META-INF/rights.xml") || zip.has("META-INF/sinf.xml") {
        return true;
    }
    match xml::read_part(zip, "META-INF/encryption.xml") {
        Ok(None) => false,
        Ok(Some(list)) => all(&list, "EncryptionMethod")
            .iter()
            .any(|method| !method.attr("Algorithm").is_some_and(|a| FONT_OBFUSCATION.contains(&a))),
        Err(_) => true,
    }
}

/// Title, author and the other Dublin Core fields the package has, as a book without
/// chapters.
fn metadata(package: &Element) -> Book {
    let Some(metadata) = first(package, "metadata") else { return Book::default() };
    let values = |name: &str| -> Vec<String> {
        all(metadata, name).iter().map(|e| e.text().split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).collect()
    };
    let title = values("title").into_iter().next();
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut add = |key: &'static str, values: Vec<String>, between: &str| {
        if !values.is_empty() {
            fields.push((key, values.join(between)));
        }
    };
    add("book", title.clone().into_iter().collect(), "");
    add("author", values("creator"), ", ");
    add("publisher", values("publisher"), ", ");
    add("language", values("language"), ", ");
    add("published", values("date").into_iter().take(1).collect(), "");
    add("identifier", values("identifier").into_iter().take(1).collect(), "");
    add("subject", values("subject"), "; ");
    Book { title, fields, ..Default::default() }
}

/// The titles the table of contents gives, by the file each entry points at: the
/// EPUB 3 navigation page when there is one, else the EPUB 2 `toc.ncx`. A file with
/// several entries is known by its first.
fn contents(zip: &mut Archive<impl Read + Seek>, items: &HashMap<&str, Item>, spine: &Element) -> HashMap<String, String> {
    /// The entries of one table of contents: where each points, and what it is called.
    fn titles(from: &str, entries: Vec<(Option<&str>, String)>) -> HashMap<String, String> {
        let mut titles = HashMap::new();
        for (href, label) in entries {
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some(href) = href.filter(|_| !label.is_empty()) {
                titles.entry(resolve(from, href)).or_insert(label);
            }
        }
        titles
    }
    let mut read = |item: Option<&Item>| item.and_then(|item| xml::read_part(zip, &item.path).ok().flatten());
    let nav = items.values().find(|item| item.is_nav());
    if let (Some(nav), Some(page)) = (nav, read(nav)) {
        // The first `nav` is the table of contents; landmarks and page lists follow.
        let toc = all(&page, "nav").into_iter().find(|n| n.attr("epub:type").is_none_or(|t| t.contains("toc")));
        let links = toc.map(|toc| all(toc, "a")).unwrap_or_default();
        let found = titles(&nav.path, links.iter().map(|a| (a.attr("href"), a.text())).collect());
        if !found.is_empty() {
            return found;
        }
    }
    let ncx = spine.attr("toc").and_then(|id| items.get(id)).or_else(|| items.values().find(|i| i.media_type.contains("ncx")));
    let (Some(ncx), Some(page)) = (ncx, read(ncx)) else { return HashMap::new() };
    let points = all(&page, "navPoint");
    let label = |point: &Element| first(point, "navLabel").map(Element::text).unwrap_or_default();
    titles(&ncx.path, points.iter().map(|p| (first(p, "content").and_then(|c| c.attr("src")), label(p))).collect())
}

static IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\[\]]*\]\([^()]*\)").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\[([^\[\]]*)\]\(<?([^()<>\s]*)>?(?:\s+"[^"]*")?\)"#).unwrap());
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:").unwrap());

/// The chapter's Markdown without its images, and with its links inside the book
/// written as [`chapter_link`]s, or as their words when they lead to no chapter.
/// Links to the web stay.
fn links(markdown: &str, from: &str, index_of: &HashMap<&str, usize>) -> String {
    let markdown = IMAGE.replace_all(markdown, "");
    let markdown = LINK.replace_all(&markdown, |found: &regex::Captures| {
        let (label, target) = (&found[1], &found[2]);
        if SCHEME.is_match(target) {
            return found[0].to_string();
        }
        match index_of.get(resolve(from, target).as_str()) {
            // A place in this same file: the words.
            Some(_) if target.starts_with('#') => label.to_string(),
            Some(index) => format!("[{label}]({})", chapter_link(*index)),
            None => label.to_string(),
        }
    });
    // Where an image stood.
    BLANK_LINES.replace_all(&markdown, "\n\n").into_owned()
}

/// The zip name `href` points at from the file `from`: relative to its folder,
/// without the `#place`, with `%20` and `..` resolved.
fn resolve(from: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or_default();
    if href.is_empty() {
        return from.to_string();
    }
    let href = decode_href(href);
    let mut steps: Vec<&str> = if href.starts_with('/') { Vec::new() } else { from.split('/').collect() };
    steps.pop();
    for step in href.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                steps.pop();
            }
            step => steps.push(step),
        }
    }
    steps.join("/")
}

/// `%20` and the like as the bytes they stand for.
fn decode_href(href: &str) -> String {
    let bytes = href.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) if bytes[i] == b'%' => {
                out.push(byte);
                i += 3;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The name of an element without its prefix: packages are written with and without
/// `opf:` and `dc:`.
fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

/// Every element called `name` below `element`, whatever its prefix, in document order.
fn all<'a>(element: &'a Element, name: &str) -> Vec<&'a Element> {
    fn walk<'a>(element: &'a Element, name: &str, found: &mut Vec<&'a Element>) {
        for child in element.elements() {
            if local(&child.name) == name {
                found.push(child);
            }
            // As deep as `xml::MAX_DEPTH` at most.
            walk(child, name, found);
        }
    }
    let mut found = Vec::new();
    walk(element, name, &mut found);
    found
}

fn first<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    all(element, name).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::zipfile::tests::{open, zip_of};

    const CONTAINER_XML: &[u8] = br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#;
    const PACKAGE: &[u8] = br#"<package><metadata><dc:title>A Book</dc:title></metadata>
        <manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="b" href="b.xhtml" media-type="application/xhtml+xml"/></manifest>
        <spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
    const A: &[u8] = b"<html><body><h1>First</h1><p>To <a href=\"b.xhtml\">the second</a>.</p></body></html>";
    const B: &[u8] = b"<html><body><h1>Second</h1><p>Text.</p></body></html>";

    fn book(entries: &[(&str, &[u8])]) -> Result<Book, String> {
        let bytes = zip_of(entries);
        read(&mut open(&bytes).unwrap(), &mut u64::MAX.clone())
    }

    fn plain() -> Vec<(&'static str, &'static [u8])> {
        vec![(CONTAINER, CONTAINER_XML), ("book.opf", PACKAGE), ("a.xhtml", A), ("b.xhtml", B)]
    }

    #[test]
    fn chapters_come_in_reading_order_with_links_between_them() {
        let book = book(&plain()).unwrap();
        assert_eq!(book.title.as_deref(), Some("A Book"));
        assert_eq!(book.fields, [("book", "A Book".to_string())]);
        let chapters: Vec<&str> = book.chapters.iter().map(|c| c.markdown.as_str()).collect();
        assert_eq!(chapters, ["# First\n\nTo [the second](chapter:1).", "# Second\n\nText."]);
        assert!(book.chapters.iter().all(|c| c.title.is_none()), "no table of contents");
    }

    #[test]
    fn protected_books_are_refused() {
        let with = |name: &'static str, content: &'static [u8]| {
            let mut entries = plain();
            entries.push((name, content));
            book(&entries).map(|b| b.chapters.len())
        };
        let protected = Err("protected (DRM)".to_string());
        assert_eq!(with("META-INF/rights.xml", b"<rights/>"), protected);
        assert_eq!(with("META-INF/sinf.xml", b"<sinf/>"), protected);
        let list = |algorithm: &str| {
            format!(r#"<encryption><enc:EncryptedData><enc:EncryptionMethod Algorithm="{algorithm}"/></enc:EncryptedData></encryption>"#)
                .into_bytes()
                .leak() as &'static [u8]
        };
        assert_eq!(with("META-INF/encryption.xml", list("http://www.w3.org/2001/04/xmlenc#aes256-cbc")), protected);
        assert_eq!(with("META-INF/encryption.xml", b"<encryption><unclosed></encryption>"), protected);
        // Only the fonts are hidden: the text is read.
        assert_eq!(with("META-INF/encryption.xml", list("http://www.idpf.org/2008/embedding")), Ok(2));
        assert_eq!(with("META-INF/encryption.xml", list("http://ns.adobe.com/pdf/enc#RC")), Ok(2));
    }

    #[test]
    fn books_that_cannot_be_read_say_why() {
        let without = |name: &str| {
            let entries: Vec<_> = plain().into_iter().filter(|(n, _)| *n != name).collect();
            book(&entries).map(|b| b.warnings).unwrap_or_else(|e| vec![e])
        };
        assert_eq!(without(CONTAINER), ["damaged or not an EPUB book (no container file)"]);
        assert_eq!(without("book.opf"), ["damaged or not an EPUB book (the package file is missing)"]);
        assert_eq!(without("a.xhtml"), ["a chapter could not be read and was left out: 'a.xhtml' is missing"]);
        let replaced = |name: &'static str, content: &'static [u8]| {
            let entries: Vec<_> = plain().into_iter().map(|(n, c)| if n == name { (n, content) } else { (n, c) }).collect();
            book(&entries).map(|b| b.chapters.len())
        };
        assert_eq!(replaced(CONTAINER, b"<container/>"), Err("damaged or not an EPUB book (the container names no package file)".into()));
        assert_eq!(replaced("book.opf", b"<package/>"), Err("damaged or not an EPUB book (the package has no reading order)".into()));
        assert!(replaced("book.opf", b"<package><spine>").is_err());
        // A spine that names nothing readable is a book without text, which the caller reports.
        assert_eq!(replaced("book.opf", b"<package><spine><itemref idref='x'/></spine></package>"), Ok(0));
    }

    #[test]
    fn the_allowance_stops_a_spine_that_repeats_one_file() {
        let big = format!("<html><body><p>{}</p></body></html>", "word ".repeat(2_000));
        let refs = r#"<itemref idref="a"/>"#.repeat(50);
        let package = format!(
            r#"<package><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{refs}</spine></package>"#
        );
        let bytes = zip_of(&[(CONTAINER, CONTAINER_XML), ("book.opf", package.as_bytes()), ("a.xhtml", big.as_bytes())]);
        let mut budget = 100_000;
        assert_eq!(read(&mut open(&bytes).unwrap(), &mut budget).map(|b| b.chapters.len()), Err("unpacks to more than 256 MB".into()));
        let many = r#"<itemref idref="a"/>"#.repeat(MAX_CHAPTERS + 1);
        let package = package.replace(&refs, &many);
        let bytes = zip_of(&[(CONTAINER, CONTAINER_XML), ("book.opf", package.as_bytes()), ("a.xhtml", b"<p>x</p>")]);
        let refused = read(&mut open(&bytes).unwrap(), &mut u64::MAX.clone()).map(|b| b.chapters.len());
        assert_eq!(refused, Err("10001 chapters in the book; up to 10000 are read".into()));
    }

    #[test]
    fn hrefs_are_resolved_from_the_file_they_are_in() {
        assert_eq!(resolve("OEBPS/book.opf", "Text/the%20tower.html#lamp"), "OEBPS/Text/the tower.html");
        assert_eq!(resolve("OEBPS/Text/a.html", "../Images/x.jpg"), "OEBPS/Images/x.jpg");
        assert_eq!(resolve("OEBPS/Text/a.html", "#here"), "OEBPS/Text/a.html");
        assert_eq!(resolve("a.html", "../../b.html"), "b.html");
        assert_eq!(resolve("OEBPS/a.html", "/b.html"), "b.html");
        assert_eq!(decode_href("100%.html"), "100%.html");
    }

    #[test]
    fn links_out_of_the_book_stay_and_images_go() {
        let index_of = HashMap::from([("t/a.html", 0), ("t/b.html", 1)]);
        let md = "![pic](../i/p.png)\n\n\n[web](https://example.org/x) [mail](mailto:a@example.org) [b](b.html#x \"title\") [self](#top) [gone](c.html) [a](a.html)";
        assert_eq!(
            links(md, "t/a.html", &index_of),
            "\n\n[web](https://example.org/x) [mail](mailto:a@example.org) [b](chapter:1) self gone [a](chapter:0)"
        );
    }

    #[test]
    fn damaged_books_are_survived() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/import/epub/lighthouse-handmade.epub");
        let bytes = std::fs::read(fixture).unwrap();
        let try_read = |bytes: &[u8]| {
            if let Ok(mut zip) = open(bytes) {
                let _ = read(&mut zip, &mut u64::MAX.clone());
            }
        };
        for end in 0..bytes.len() {
            try_read(&bytes[..end]);
        }
        for at in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[at] ^= 0x5A;
            try_read(&bad);
        }
        // Damage inside the parts, which a flipped byte in packed data seldom reaches.
        for (name, part) in plain() {
            for end in 0..part.len() {
                let entries: Vec<_> = plain().into_iter().map(|(n, c)| if n == name { (n, &part[..end]) } else { (n, c) }).collect();
                let _ = book(&entries);
            }
        }
    }
}
