//! OpenDocument text (`.odt`, `.ott`): a zip with the text in `content.xml`.
//!
//! Kept and dropped as for Word files (see `docx.rs`): paragraphs, headings, bold and
//! italic, lists, tables, links, footnotes, endnotes and comments are kept; images,
//! headers and footers and deleted text of tracked changes are dropped.

use std::collections::{HashMap, HashSet};

use super::document::{self, Block, Document, Span, parse_document_date};
use super::xml::{self, Element, MAX_PART_BYTES, Node, read_part};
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
    let content = read_part(zip, "content.xml")?.ok_or("content.xml is missing")?;
    let mut styles = Styles::default();
    if let Some(shared) = read_part(zip, "styles.xml").ok().flatten() {
        styles.read(&shared, false, 0);
    }
    styles.read(&content, true, 0);
    styles.inherit();

    let mut reader = Reader { styles, blocks: Vec::new(), notes: Vec::new(), note_count: 0, comments: Vec::new() };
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
    let created_at = read_part(zip, "meta.xml")
        .ok()
        .flatten()
        .and_then(|meta| meta.descendant("meta:creation-date").and_then(|d| parse_document_date(&d.text())));
    Ok(Document { markdown: document::render(&blocks), created_at, warnings: Vec::new() })
}

/// What the styles of a document say that Markdown can keep.
#[derive(Default)]
struct Styles {
    /// Text styles and whether they set bold and italic (`None`: they do not say).
    text: HashMap<String, (Option<bool>, Option<bool>)>,
    /// The same for the paragraph styles a document makes for itself (`P3`): this is how
    /// a paragraph that is bold as a whole is stored. Named paragraph styles are left
    /// out, or every table heading and caption would be marked bold.
    paragraph: HashMap<String, (Option<bool>, Option<bool>)>,
    /// Paragraph style to heading level, for `Heading N`, `Title` and styles based on them.
    headings: HashMap<String, u8>,
    parents: HashMap<String, String>,
    /// List style to the levels (1-based) that are numbered.
    ordered: HashMap<String, HashSet<usize>>,
}

impl Styles {
    /// `automatic`: the styles are the document's own (`content.xml`), not named ones.
    fn read(&mut self, parent: &Element, automatic: bool, depth: usize) {
        for e in parent.elements() {
            match e.name.as_str() {
                "style:style" => {
                    let Some(name) = e.attr("style:name") else { continue };
                    let set = e.child("style:text-properties").map(|text| {
                        let bold = text.attr("fo:font-weight").map(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600));
                        let italic = text.attr("fo:font-style").map(|s| matches!(s, "italic" | "oblique"));
                        (bold, italic)
                    });
                    match (e.attr("style:family"), set) {
                        (Some("text"), Some(set)) => {
                            self.text.insert(name.to_string(), set);
                        }
                        (Some("paragraph"), Some(set)) if automatic => {
                            self.paragraph.insert(name.to_string(), set);
                        }
                        _ => {}
                    }
                    if let Some(parent) = e.attr("style:parent-style-name") {
                        self.parents.insert(name.to_string(), parent.to_string());
                    }
                    if let Some(level) = heading_level(name) {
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
                "office:styles" | "office:automatic-styles" if depth < 4 => self.read(e, automatic, depth + 1),
                _ => {}
            }
        }
    }

    /// A style based on a heading style, however many steps away, is a heading style.
    fn inherit(&mut self) {
        let mut inherited = Vec::new();
        for name in self.parents.keys() {
            let mut at = name;
            for _ in 0..10 {
                if let Some(level) = self.headings.get(at).copied().or_else(|| heading_level(at)) {
                    inherited.push((name.clone(), level));
                    break;
                }
                let Some(parent) = self.parents.get(at) else { break };
                at = parent;
            }
        }
        self.headings.extend(inherited);
    }
}

/// `Heading_20_2` (the name of the built-in style `Heading 2`) as 2; `Title` as 1.
fn heading_level(style: &str) -> Option<u8> {
    if style == "Title" {
        return Some(1);
    }
    let n = style.strip_prefix("Heading_20_").or_else(|| style.strip_prefix("Heading "))?;
    n.parse::<u8>().ok().filter(|n| (1..=10).contains(n)).map(|n| n.min(6))
}

struct Reader {
    styles: Styles,
    blocks: Vec<Block>,
    /// Footnotes and endnotes: label and inline Markdown.
    notes: Vec<(String, String)>,
    /// Notes met so far, also those still being read: a note may sit inside a note.
    note_count: usize,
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
                "text:list-item" => self.list_item(e, list, level, depth),
                // A list's heading line: text above the items, without a marker.
                "text:list-header" => self.blocks(e, None, 0, depth + 1),
                "text:tracked-changes" | "office:forms" | "text:sequence-decls" => {}
                // List items, sections, index bodies: what they wrap is content.
                _ => self.blocks(e, list, level, depth + 1),
            }
        }
    }

    /// One item of a list. Its first paragraph is the item; further paragraphs belong
    /// to the same item and continue its line. Lists inside it are items one level down.
    fn list_item(&mut self, item: &Element, list: Option<&str>, level: usize, depth: usize) {
        let mut first: Option<usize> = None;
        for e in item.elements() {
            match (e.name.as_str(), first) {
                ("text:p" | "text:h", Some(index)) => {
                    let mut spans = vec![Span::plain(" ")];
                    self.inline(e, &Inherited::default(), &mut spans, &mut Vec::new(), 0);
                    if let Some(Block::ListItem { spans: item_spans, .. }) = self.blocks.get_mut(index) {
                        item_spans.extend(spans);
                    }
                }
                ("text:p" | "text:h", None) => {
                    first = Some(self.blocks.len());
                    self.paragraph(e, list, level);
                }
                ("text:list", _) => self.blocks(e, e.attr("text:style-name").or(list), level + 1, depth + 1),
                _ => {}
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
        // A heading is not marked bold as well.
        let (bold, italic) = style.filter(|_| heading.is_none()).and_then(|s| self.styles.paragraph.get(s)).copied().unwrap_or_default();
        let inherited = Inherited { bold: bold.unwrap_or(false), italic: italic.unwrap_or(false), link: None };
        let mut spans = Vec::new();
        let mut boxes = Vec::new();
        self.inline(p, &inherited, &mut spans, &mut boxes, 0);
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
                    let style = e.attr("text:style-name").and_then(|s| self.styles.text.get(s)).copied().unwrap_or_default();
                    let inner = Inherited {
                        bold: style.0.unwrap_or(inherited.bold),
                        italic: style.1.unwrap_or(inherited.italic),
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
                    let count = e.attr("text:c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).clamp(1, 16);
                    spans.push(span(" ".repeat(count)));
                }
                "text:tab" => spans.push(span(" ".into())),
                "text:line-break" => spans.push(span("\n".into())),
                "text:note" => {
                    let endnote = e.attr("text:note-class") == Some("endnote");
                    self.note_count += 1;
                    let label = format!("{}{}", if endnote { "e" } else { "" }, self.note_count);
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
            for cell in row.elements() {
                match cell.name.as_str() {
                    "table:table-cell" => cells.push(self.flat_text(cell)),
                    // Covered by a merged cell: empty, so the cells after it stay in place.
                    "table:covered-table-cell" => cells.push(String::new()),
                    _ => {}
                }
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
            <style:style style:name="P1" style:family="paragraph" style:parent-style-name="Heading_20_1"/>
            <style:style style:name="Own" style:family="paragraph" style:parent-style-name="P1"><style:text-properties fo:font-weight="bold"/></style:style>
            <style:style style:name="P2" style:family="paragraph" style:parent-style-name="Own"/>
            <style:style style:name="P3" style:family="paragraph"><style:text-properties fo:font-weight="bold"/></style:style>"#;
        let body = r##"<text:p text:style-name="P1">Ferry notes</text:p>
            <text:h text:outline-level="2">What we took</text:h>
            <text:p>The ferry to <text:span text:style-name="T1">Vlie<text:span text:style-name="T2">land</text:span></text:span> was <text:span text:style-name="T2">late</text:span>.<text:s text:c="3"/>Again<text:line-break/>and<text:tab/>again.</text:p>
            <text:p>See the <text:a xlink:href="https://example.com/ferry"><text:span text:style-name="Internet_20_link">ferry site</text:span></text:a> or <text:a xlink:href="#top">the top</text:a>.</text:p>
            <text:p text:style-name="P2">Deep heading</text:p>
            <text:p text:style-name="P3">All bold, <text:span text:style-name="T2">but not here</text:span>.</text:p>"##;
        assert_eq!(
            markdown(&odt(styles, body)),
            "# Ferry notes\n\n## What we took\n\nThe ferry to **Vlie***land* was *late*.   Again\nand again.\n\n\
             See the [ferry site](https://example.com/ferry) or the top.\n\n# Deep heading\n\n**All bold,** *but not here***.**\n"
        );
    }

    #[test]
    fn lists_follow_their_list_style() {
        let styles = r#"<text:list-style style:name="L1"><text:list-level-style-bullet text:level="1"/><text:list-level-style-number text:level="2"/></text:list-style>
            <text:list-style style:name="L2"><text:list-level-style-number text:level="1"/></text:list-style>"#;
        let body = r#"<text:list text:style-name="L1"><text:list-item><text:p>Bread</text:p><text:list><text:list-item><text:p>Rye</text:p></text:list-item></text:list></text:list-item>
            <text:list-item><text:p>Cheese</text:p><text:p>from Gouda</text:p></text:list-item></text:list>
            <text:list text:style-name="L2"><text:list-header><text:p>Board</text:p></text:list-header><text:list-item><text:p>Arrive</text:p></text:list-item></text:list>
            <text:list><text:list-item><text:p>No style</text:p></text:list-item></text:list>"#;
        assert_eq!(markdown(&odt(styles, body)), "- Bread\n    1. Rye\n- Cheese from Gouda\n\nBoard\n\n1. Arrive\n\n- No style\n");
    }

    #[test]
    fn tables_notes_comments_and_text_boxes() {
        let body = r#"<table:table><table:table-column/><table:table-header-rows><table:table-row><table:table-cell><text:p>Day</text:p></table:table-cell><table:table-cell><text:p>Departure</text:p></table:table-cell></table:table-row></table:table-header-rows>
            <table:table-row><table:table-cell><text:p>Monday</text:p></table:table-cell><table:covered-table-cell/><table:table-cell><text:p>09:00</text:p><text:p>a|b</text:p></table:table-cell></table:table-row></table:table>
            <text:p>Text<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Says the skipper<text:note text:note-class="footnote"><text:note-body><text:p>Inner</text:p></text:note-body></text:note></text:p></text:note-body></text:note>
              more<text:note text:note-class="endnote"><text:note-citation>i</text:note-citation><text:note-body><text:p>At the end</text:p></text:note-body></text:note>
              <office:annotation><dc:creator>Jan</dc:creator><dc:date>2020-01-01T00:00:00</dc:date><text:p>Check this</text:p></office:annotation>
              <draw:frame><draw:text-box><text:p>In a box</text:p></draw:text-box></draw:frame><draw:frame><draw:image xlink:href="Pictures/a.png"/></draw:frame></text:p>
            <text:section><text:p>In a section</text:p></text:section>
            <text:tracked-changes><text:changed-region><text:deletion><text:p>Deleted</text:p></text:deletion></text:changed-region></text:tracked-changes>"#;
        assert_eq!(
            markdown(&odt("", body)),
            "| Day | Departure |  |\n| --- | --- | --- |\n| Monday |  | 09:00 a\\|b |\n\nText[^1] more[^e3]\n\nIn a box\n\nIn a section\n\n\
             [^2]: Inner\n\n[^1]: Says the skipper[^2]\n\n[^e3]: At the end\n\n**Comments**\n\n- Jan: Check this\n"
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
