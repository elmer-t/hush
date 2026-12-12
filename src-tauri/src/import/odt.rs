//! OpenDocument text (`.odt`, `.ott`): a zip with the text in `content.xml`.
//!
//! Kept and dropped as for Word files (see `docx.rs`): paragraphs, headings, bold and
//! italic, lists, tables, links, footnotes, endnotes and comments are kept; images,
//! headers and footers and deleted text of tracked changes are dropped.

use std::collections::{HashMap, HashSet};

use super::document::{self, Block, Document, Span, parse_document_date};
use super::docx::MAX_PART_BYTES;
use super::xml::{self, Element, Node};
use std::io::{Read, Seek};

use super::zipfile::Archive;

/// Whether this zip is an OpenDocument text: it says so, or looks like one.
pub fn is_odt(zip: &mut Archive<impl Read + Seek>) -> bool {
    if !zip.has("content.xml") {
        return false;
    }
    match zip.read_optional("mimetype", 200) {
        Ok(Some(mimetype)) => String::from_utf8_lossy(&mimetype).trim().starts_with("application/vnd.oasis.opendocument.text"),
        // Some writers leave the mimetype entry out.
        _ => zip.has("META-INF/manifest.xml"),
    }
}

pub fn convert(zip: &mut Archive<impl Read + Seek>) -> Result<Document, String> {
    // A password does not encrypt the zip but each part; the manifest says so.
    if let Ok(Some(manifest)) = zip.read_optional("META-INF/manifest.xml", MAX_PART_BYTES)
        && String::from_utf8_lossy(&manifest).contains("encryption-data")
    {
        return Err("password-protected".into());
    }
    let content = part(zip, "content.xml")?.ok_or("content.xml is missing")?;
    let mut styles = Styles::default();
    if let Some(shared) = part(zip, "styles.xml").ok().flatten() {
        styles.read(&shared, 0);
    }
    styles.read(&content, 0);

    let mut reader = Reader { styles, blocks: Vec::new(), notes: Vec::new(), comments: Vec::new() };
    if let Some(text) = content.child("office:body").and_then(|b| b.child("office:text")) {
        reader.blocks(text, None, 0, 0);
    }
    let mut blocks = reader.blocks;
    blocks.extend(reader.notes.into_iter().map(|(label, text)| Block::Footnote(label, text)));
    if !reader.comments.is_empty() {
        blocks.push(Block::Paragraph(vec![Span { bold: true, ..Span::plain("Comments") }]));
        blocks.extend(
            reader.comments.into_iter().map(|c| Block::ListItem { depth: 0, ordered: false, spans: vec![Span::raw(c)] }),
        );
    }
    let created_at = part(zip, "meta.xml")
        .ok()
        .flatten()
        .and_then(|meta| meta.descendant("meta:creation-date").and_then(|d| parse_document_date(&d.text())));
    Ok(Document { markdown: document::render(&blocks), created_at, warnings: Vec::new() })
}

fn part(zip: &mut Archive<impl Read + Seek>, name: &str) -> Result<Option<Element>, String> {
    match zip.read_optional(name, MAX_PART_BYTES).map_err(|e| e.to_string())? {
        Some(bytes) => xml::parse(&String::from_utf8_lossy(&bytes)).map(Some),
        None => Ok(None),
    }
}

/// What the styles of a document say that Markdown can keep.
#[derive(Default)]
struct Styles {
    bold: HashSet<String>,
    italic: HashSet<String>,
    /// Paragraph style to heading level, for styles based on `Heading N`.
    headings: HashMap<String, u8>,
    /// List style to the levels (1-based) that are numbered.
    ordered: HashMap<String, HashSet<usize>>,
}

impl Styles {
    fn read(&mut self, parent: &Element, depth: usize) {
        for e in parent.elements() {
            match e.name.as_str() {
                "style:style" => {
                    let Some(name) = e.attr("style:name") else { continue };
                    if let Some(text) = e.child("style:text-properties") {
                        if text.attr("fo:font-weight").is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600)) {
                            self.bold.insert(name.to_string());
                        }
                        if matches!(text.attr("fo:font-style"), Some("italic" | "oblique")) {
                            self.italic.insert(name.to_string());
                        }
                    }
                    if let Some(level) = heading_level(name).or_else(|| e.attr("style:parent-style-name").and_then(heading_level)) {
                        self.headings.insert(name.to_string(), level);
                    }
                }
                "text:list-style" => {
                    let Some(name) = e.attr("style:name") else { continue };
                    let numbered = e
                        .elements()
                        .filter(|l| l.name == "text:list-level-style-number")
                        .filter_map(|l| l.attr("text:level")?.parse().ok())
                        .collect();
                    self.ordered.insert(name.to_string(), numbered);
                }
                "office:styles" | "office:automatic-styles" if depth < 4 => self.read(e, depth + 1),
                _ => {}
            }
        }
    }
}

/// `Heading_20_2` (the name of the built-in style `Heading 2`) as 2.
fn heading_level(style: &str) -> Option<u8> {
    let n = style.strip_prefix("Heading_20_").or_else(|| style.strip_prefix("Heading "))?;
    n.parse::<u8>().ok().filter(|n| (1..=10).contains(n)).map(|n| n.min(6))
}

struct Reader {
    styles: Styles,
    blocks: Vec<Block>,
    /// Footnotes and endnotes: label and inline Markdown.
    notes: Vec<(String, String)>,
    comments: Vec<String>,
}

#[derive(Clone, Default)]
struct Inherited {
    bold: bool,
    italic: bool,
    link: Option<String>,
}

impl Reader {
    /// Block-level content. `list` is the style of the list being read and `level` how
    /// deep in it (0 outside a list).
    fn blocks(&mut self, parent: &Element, list: Option<&str>, level: usize, depth: usize) {
        if depth > xml::MAX_DEPTH {
            return;
        }
        for e in parent.elements() {
            match e.name.as_str() {
                "text:h" | "text:p" => self.paragraph(e, list, level),
                "text:list" => {
                    // A nested list without a style of its own continues its parent's.
                    let style = e.attr("text:style-name").or(list);
                    self.blocks(e, style, level + 1, depth + 1);
                }
                "table:table" => {
                    let rows = self.table(e);
                    if rows.iter().any(|r| r.iter().any(|c| !c.is_empty())) {
                        self.blocks.push(Block::Table(rows));
                    }
                }
                "text:tracked-changes" | "office:forms" | "text:sequence-decls" => {}
                // List items, sections, index bodies: what they wrap is content.
                _ => self.blocks(e, list, level, depth + 1),
            }
        }
    }

    fn paragraph(&mut self, p: &Element, list: Option<&str>, level: usize) {
        let style = p.attr("text:style-name");
        let heading = if p.name == "text:h" {
            Some(p.attr("text:outline-level").and_then(|l| l.parse::<u8>().ok()).unwrap_or(1).clamp(1, 6))
        } else {
            style.and_then(|s| self.styles.headings.get(s).copied())
        };
        let mut spans = Vec::new();
        let mut boxes = Vec::new();
        self.inline(p, &Inherited::default(), &mut spans, &mut boxes, 0);
        self.blocks.push(match heading {
            Some(heading) => Block::Heading(heading, spans),
            None if level > 0 => {
                let ordered = list.and_then(|l| self.styles.ordered.get(l)).is_some_and(|levels| levels.contains(&level));
                Block::ListItem { depth: level - 1, ordered, spans }
            }
            None => Block::Paragraph(spans),
        });
        for text_box in boxes {
            self.blocks(text_box, None, 0, 0);
        }
    }

    fn inline<'a>(
        &mut self,
        parent: &'a Element,
        inherited: &Inherited,
        spans: &mut Vec<Span>,
        boxes: &mut Vec<&'a Element>,
        depth: usize,
    ) {
        if depth > xml::MAX_DEPTH {
            return;
        }
        let span = |text: String| Span { text, bold: inherited.bold, italic: inherited.italic, link: inherited.link.clone(), raw: false };
        for node in &parent.children {
            let e = match node {
                Node::Text(text) => {
                    // As in HTML, a run of spaces and line ends in the file is one space;
                    // more are written as `text:s`.
                    let mut collapsed = String::with_capacity(text.len());
                    for c in text.chars() {
                        let space = c.is_ascii_whitespace();
                        if !(space && collapsed.ends_with(' ')) {
                            collapsed.push(if space { ' ' } else { c });
                        }
                    }
                    spans.push(span(collapsed));
                    continue;
                }
                Node::Element(e) => e,
            };
            match e.name.as_str() {
                "text:span" => {
                    let style = e.attr("text:style-name").unwrap_or_default();
                    let inner = Inherited {
                        bold: inherited.bold || self.styles.bold.contains(style),
                        italic: inherited.italic || self.styles.italic.contains(style),
                        link: inherited.link.clone(),
                    };
                    self.inline(e, &inner, spans, boxes, depth + 1);
                }
                "text:a" => {
                    // A link into the document itself (`#heading`) leads nowhere in a note.
                    let link = e.attr("xlink:href").filter(|h| !h.starts_with('#')).map(str::to_string);
                    self.inline(e, &Inherited { link: link.or_else(|| inherited.link.clone()), ..inherited.clone() }, spans, boxes, depth + 1);
                }
                "text:s" => {
                    let count = e.attr("text:c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(1000);
                    spans.push(span(" ".repeat(count)));
                }
                "text:tab" => spans.push(span(" ".into())),
                "text:line-break" => spans.push(span("\n".into())),
                "text:note" => {
                    let endnote = e.attr("text:note-class") == Some("endnote");
                    let label = format!("{}{}", if endnote { "e" } else { "" }, self.notes.len() + 1);
                    let text = e.child("text:note-body").map(|b| self.flat_text(b)).unwrap_or_default();
                    if !text.is_empty() {
                        spans.push(Span::raw(format!("[^{label}]")));
                        self.notes.push((label, text));
                    }
                }
                "office:annotation" => {
                    let text = self.flat_text(e);
                    let author = e.child("dc:creator").map(|c| c.text()).filter(|a| !a.trim().is_empty());
                    match (author, text.is_empty()) {
                        (_, true) => {}
                        (Some(author), false) => self.comments.push(format!("{}: {text}", document::escape(author.trim()))),
                        (None, false) => self.comments.push(text),
                    }
                }
                "draw:frame" | "draw:custom-shape" | "draw:rect" | "draw:g" => e.descendants("draw:text-box", boxes),
                "office:annotation-end" | "text:bookmark" | "text:bookmark-start" | "text:bookmark-end" | "text:change"
                | "text:change-start" | "text:change-end" | "text:soft-page-break" | "text:note-citation" => {}
                _ => self.inline(e, inherited, spans, boxes, depth + 1),
            }
        }
    }

    fn table(&mut self, table: &Element) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        let mut found = Vec::new();
        table.descendants("table:table-row", &mut found);
        for row in found {
            let mut cells = Vec::new();
            for cell in row.elements().filter(|c| c.name == "table:table-cell") {
                cells.push(self.flat_text(cell));
            }
            rows.push(cells);
        }
        rows
    }

    /// The paragraphs below `parent` as one line of inline Markdown, joined with spaces.
    fn flat_text(&mut self, parent: &Element) -> String {
        let mut paragraphs = Vec::new();
        collect_paragraphs(parent, &mut paragraphs, 0);
        let mut parts = Vec::new();
        for p in paragraphs {
            let mut spans = Vec::new();
            self.inline(p, &Inherited::default(), &mut spans, &mut Vec::new(), 0);
            let text = document::inline(&spans);
            if !text.is_empty() {
                parts.push(text);
            }
        }
        parts.join(" ")
    }
}

/// Every `text:p` and `text:h` below `parent`, also inside tables and lists.
fn collect_paragraphs<'a>(parent: &'a Element, found: &mut Vec<&'a Element>, depth: usize) {
    if depth > xml::MAX_DEPTH {
        return;
    }
    for e in parent.elements() {
        match e.name.as_str() {
            "text:p" | "text:h" => found.push(e),
            _ => collect_paragraphs(e, found, depth + 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::zipfile::tests::{open, zip_of};
    use super::*;

    const MIME: &[u8] = b"application/vnd.oasis.opendocument.text";

    fn odt(styles: &str, body: &str) -> Vec<u8> {
        let content = format!(
            "<office:document-content><office:automatic-styles>{styles}</office:automatic-styles>\
             <office:body><office:text>{body}</office:text></office:body></office:document-content>"
        );
        zip_of(&[("mimetype", MIME), ("content.xml", content.as_bytes())])
    }

    fn markdown(bytes: &[u8]) -> String {
        convert(&mut open(bytes).unwrap()).unwrap().markdown
    }

    #[test]
    fn headings_spans_links_and_spacing() {
        let styles = r#"<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
            <style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic" fo:font-weight="normal"/></style:style>
            <style:style style:name="P1" style:family="paragraph" style:parent-style-name="Heading_20_1"/>"#;
        let body = r##"<text:p text:style-name="P1">Ferry notes</text:p>
            <text:h text:outline-level="2">What we took</text:h>
            <text:p>The ferry to <text:span text:style-name="T1">Vlie<text:span text:style-name="T2">land</text:span></text:span> was <text:span text:style-name="T2">late</text:span>.<text:s text:c="3"/>Again<text:line-break/>and<text:tab/>again.</text:p>
            <text:p>See the <text:a xlink:href="https://example.com/ferry"><text:span text:style-name="Internet_20_link">ferry site</text:span></text:a> or <text:a xlink:href="#top">the top</text:a>.</text:p>"##;
        assert_eq!(
            markdown(&odt(styles, body)),
            "# Ferry notes\n\n## What we took\n\nThe ferry to **Vlie*****land*** was *late*.   Again\nand again.\n\n\
             See the [ferry site](https://example.com/ferry) or the top.\n"
        );
    }

    #[test]
    fn lists_follow_their_list_style() {
        let styles = r#"<text:list-style style:name="L1"><text:list-level-style-bullet text:level="1"/><text:list-level-style-number text:level="2"/></text:list-style>
            <text:list-style style:name="L2"><text:list-level-style-number text:level="1"/></text:list-style>"#;
        let body = r#"<text:list text:style-name="L1"><text:list-item><text:p>Bread</text:p><text:list><text:list-item><text:p>Rye</text:p></text:list-item></text:list></text:list-item>
            <text:list-item><text:p>Cheese</text:p></text:list-item></text:list>
            <text:list text:style-name="L2"><text:list-header><text:p>Board</text:p></text:list-header><text:list-item><text:p>Arrive</text:p></text:list-item></text:list>
            <text:list><text:list-item><text:p>No style</text:p></text:list-item></text:list>"#;
        assert_eq!(markdown(&odt(styles, body)), "- Bread\n    1. Rye\n- Cheese\n\n1. Board\n2. Arrive\n\n- No style\n");
    }

    #[test]
    fn tables_notes_comments_and_text_boxes() {
        let body = r#"<table:table><table:table-column/><table:table-header-rows><table:table-row><table:table-cell><text:p>Day</text:p></table:table-cell><table:table-cell><text:p>Departure</text:p></table:table-cell></table:table-row></table:table-header-rows>
            <table:table-row><table:table-cell><text:p>Monday</text:p></table:table-cell><table:table-cell><text:p>09:00</text:p><text:p>a|b</text:p></table:table-cell><table:covered-table-cell/></table:table-row></table:table>
            <text:p>Text<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Says the skipper</text:p></text:note-body></text:note>
              more<text:note text:note-class="endnote"><text:note-citation>i</text:note-citation><text:note-body><text:p>At the end</text:p></text:note-body></text:note>
              <office:annotation><dc:creator>Jan</dc:creator><dc:date>2020-01-01T00:00:00</dc:date><text:p>Check this</text:p></office:annotation>
              <draw:frame><draw:text-box><text:p>In a box</text:p></draw:text-box></draw:frame><draw:frame><draw:image xlink:href="Pictures/a.png"/></draw:frame></text:p>
            <text:section><text:p>In a section</text:p></text:section>
            <text:tracked-changes><text:changed-region><text:deletion><text:p>Deleted</text:p></text:deletion></text:changed-region></text:tracked-changes>"#;
        assert_eq!(
            markdown(&odt("", body)),
            "| Day | Departure |\n| --- | --- |\n| Monday | 09:00 a\\|b |\n\nText[^1] more[^e2]\n\nIn a box\n\nIn a section\n\n\
             [^1]: Says the skipper\n\n[^e2]: At the end\n\n**Comments**\n\n- Jan: Check this\n"
        );
    }

    #[test]
    fn detection_date_and_password() {
        let content = b"<office:document-content><office:body><office:text><text:p>Hi</text:p></office:text></office:body></office:document-content>";
        let meta = b"<office:document-meta><office:meta><meta:creation-date>2004-03-12T10:15:00.5</meta:creation-date></office:meta></office:document-meta>";
        let bytes = zip_of(&[("mimetype", MIME), ("content.xml", content), ("meta.xml", meta)]);
        let mut zip = open(&bytes).unwrap();
        assert!(is_odt(&mut zip));
        let doc = convert(&mut zip).unwrap();
        assert_eq!((doc.markdown.as_str(), doc.created_at), ("Hi\n", Some(1_079_086_500_000)));

        let sheet = zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("content.xml", content)]);
        assert!(!is_odt(&mut open(&sheet).unwrap()), "a spreadsheet is not a text document");
        assert!(!is_odt(&mut open(&zip_of(&[("word/document.xml", b"")])).unwrap()));

        let manifest = br#"<manifest:manifest><manifest:file-entry manifest:full-path="content.xml"><manifest:encryption-data/></manifest:file-entry></manifest:manifest>"#;
        let locked = zip_of(&[("mimetype", MIME), ("content.xml", b"\x01\x02garbage"), ("META-INF/manifest.xml", manifest)]);
        assert_eq!(convert(&mut open(&locked).unwrap()).unwrap_err(), "password-protected");
    }

    #[test]
    fn damaged_content_is_an_error_not_a_panic() {
        let content = r#"<office:document-content><office:body><office:text><text:list><text:list-item><text:p>a<text:s text:c="x"/></text:p></text:list-item></text:list><table:table><table:table-row/></table:table></office:text></office:body></office:document-content>"#;
        for end in 0..content.len() {
            let bytes = zip_of(&[("mimetype", MIME), ("content.xml", content[..end].as_bytes())]);
            let _ = convert(&mut open(&bytes).unwrap());
        }
        let bytes = zip_of(&[("mimetype", MIME), ("content.xml", content.as_bytes())]);
        assert_eq!(markdown(&bytes), "- a\n");
    }
}
