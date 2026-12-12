//! Word `.docx` (also `.dotx`, `.docm`): a zip with the text in `word/document.xml`.
//!
//! Kept: paragraphs, headings (from the heading styles), bold and italic, lists, tables,
//! hyperlinks, footnotes, endnotes and comments (at the end), text boxes (after the
//! paragraph they hang on). Dropped: images, headers and footers, deleted text of
//! tracked changes, field codes (the field's result stays).

use std::collections::HashMap;

use super::document::{self, Block, Document, Span, parse_document_date};
use super::xml::{self, Element, read_part};
use std::io::{Read, Seek};

use super::zipfile::Archive;

const DEFAULT_MAIN: &str = "word/document.xml";

/// Whether this zip is a Word document: it has the main part, under Word's usual name
/// or the one its package relationships give.
pub fn is_docx(zip: &mut Archive<impl Read + Seek>) -> bool {
    zip.has(DEFAULT_MAIN) || main_part(zip).is_some_and(|main| main.starts_with("word/"))
}

pub fn convert(zip: &mut Archive<impl Read + Seek>) -> Result<Document, String> {
    let main = main_part(zip).unwrap_or_else(|| DEFAULT_MAIN.to_string());
    let rels = relationships(zip, &main);
    let body_xml = read_part(zip, &main)?.ok_or("the document part is missing")?;
    let part_of = |kind: &str, default: &str| {
        rels.iter().find(|r| !r.external && r.kind.ends_with(kind)).map_or_else(|| resolve(&main, default), |r| resolve(&main, &r.target))
    };
    // The parts beside the body are optional: a damaged one costs what it held, not the text.
    let optional = |zip: &mut Archive<_>, kind: &str, default: &str| {
        let name = part_of(kind, default);
        read_part(zip, &name).ok().flatten().map(|part| (name, part))
    };
    let styles = optional(zip, "/styles", "styles.xml").map(|(_, styles)| Styles::read(&styles)).unwrap_or_default();
    let numbering = optional(zip, "/numbering", "numbering.xml");
    let mut reader = Reader {
        styles,
        ordered: numbering.as_ref().map(|(_, n)| ordered_lists(n)).unwrap_or_default(),
        links: external_links(&rels),
        fields: Vec::new(),
        blocks: Vec::new(),
    };
    if let Some(body) = body_xml.child("w:body") {
        reader.blocks(body, 0);
    }
    let mut blocks = std::mem::take(&mut reader.blocks);

    for (file, element, prefix) in [("footnotes.xml", "w:footnote", ""), ("endnotes.xml", "w:endnote", "e")] {
        let kind = format!("/{}", file.trim_end_matches(".xml"));
        let Some((name, notes)) = optional(zip, &kind, file) else { continue };
        reader.start_part(external_links(&relationships(zip, &name)));
        for note in notes.elements().filter(|n| n.name == element && n.attr("w:type").is_none()) {
            let text = reader.flat_text(note);
            if let (Some(id), false) = (note.attr("w:id"), text.is_empty()) {
                blocks.push(Block::Footnote(format!("{prefix}{id}"), text));
            }
        }
    }
    if let Some((name, comments)) = optional(zip, "/comments", "comments.xml") {
        reader.start_part(external_links(&relationships(zip, &name)));
        let comments: Vec<Block> = comments
            .elements()
            .filter(|c| c.name == "w:comment")
            .filter_map(|c| {
                let text = reader.flat_text(c);
                let author = c.attr("w:author").map(str::trim).filter(|a| !a.is_empty());
                let line = match author {
                    Some(author) => format!("{}: {text}", document::escape(author)),
                    None => text.clone(),
                };
                (!text.is_empty()).then(|| Block::ListItem { depth: 0, ordered: false, spans: vec![Span::raw(line)] })
            })
            .collect();
        if !comments.is_empty() {
            blocks.push(Block::Paragraph(vec![Span { bold: true, ..Span::plain("Comments") }]));
            blocks.extend(comments);
        }
    }

    let created_at = read_part(zip, "docProps/core.xml")
        .ok()
        .flatten()
        .and_then(|core| core.child("dcterms:created").and_then(|c| parse_document_date(&c.text())));
    Ok(Document { markdown: document::render(&blocks), created_at, warnings: Vec::new() })
}

struct Relationship {
    id: String,
    kind: String,
    target: String,
    external: bool,
}

/// The main document part according to the package relationships, when it exists.
fn main_part(zip: &mut Archive<impl Read + Seek>) -> Option<String> {
    let rels = read_part(zip, "_rels/.rels").ok().flatten()?;
    let name = rels
        .elements()
        .find(|r| r.attr("Type").is_some_and(|t| t.ends_with("/officeDocument")))
        .and_then(|r| r.attr("Target"))?
        .trim_start_matches('/')
        .to_string();
    zip.has(&name).then_some(name)
}

/// Relationship id to URL, for hyperlinks.
fn external_links(rels: &[Relationship]) -> HashMap<String, String> {
    rels.iter().filter(|r| r.external).map(|r| (r.id.clone(), r.target.clone())).collect()
}

/// The relationships of one part (`word/_rels/document.xml.rels` for `word/document.xml`).
fn relationships(zip: &mut Archive<impl Read + Seek>, part: &str) -> Vec<Relationship> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    let Some(rels) = read_part(zip, &name).ok().flatten() else { return Vec::new() };
    rels.elements()
        .filter_map(|r| {
            Some(Relationship {
                id: r.attr("Id")?.to_string(),
                kind: r.attr("Type").unwrap_or_default().to_string(),
                target: r.attr("Target")?.to_string(),
                external: r.attr("TargetMode") == Some("External"),
            })
        })
        .collect()
}

/// A relationship target as a part name: relative to the main part's folder, or
/// absolute with a leading `/`.
fn resolve(main: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    match main.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{target}"),
        None => target.to_string(),
    }
}

/// What a paragraph style makes of its paragraphs.
#[derive(Default, Clone)]
struct ParagraphStyle {
    heading: Option<u8>,
    /// The list (`numId`) and level the style puts its paragraphs in (`List Bullet`).
    list: Option<(String, usize)>,
}

/// What the styles part says that Markdown can keep, by style id.
#[derive(Default)]
struct Styles {
    paragraph: HashMap<String, ParagraphStyle>,
    /// Character styles (`Strong`, `Emphasis`) and whether they set bold and italic.
    character: HashMap<String, (Option<bool>, Option<bool>)>,
}

/// A style inherits from `w:basedOn`; chains longer than this are cut (and loops with them).
const MAX_STYLE_CHAIN: usize = 10;

impl Styles {
    /// The id is translated with Word's language (`Kop1`), the name is not
    /// (`heading 1`), so the name decides; an outline level counts too.
    fn read(styles: &Element) -> Self {
        let mut own_paragraph: HashMap<&str, ParagraphStyle> = HashMap::new();
        let mut own_character: HashMap<&str, (Option<bool>, Option<bool>)> = HashMap::new();
        let mut based_on: HashMap<&str, &str> = HashMap::new();
        for style in styles.elements().filter(|s| s.name == "w:style") {
            let Some(id) = style.attr("w:styleId") else { continue };
            if let Some(parent) = style.child("w:basedOn").and_then(|b| b.attr("w:val")) {
                based_on.insert(id, parent);
            }
            if style.attr("w:type") == Some("character") {
                let rpr = style.child("w:rPr");
                own_character.insert(id, (rpr.and_then(|r| toggle(r, "w:b")), rpr.and_then(|r| toggle(r, "w:i"))));
                continue;
            }
            let name = style.child("w:name").and_then(|n| n.attr("w:val")).unwrap_or_default().to_lowercase();
            let by_name = match name.strip_prefix("heading ").or_else(|| name.strip_prefix("heading")) {
                Some(n) => n.trim().parse::<u8>().ok().filter(|n| (1..=9).contains(n)),
                None if name == "title" => Some(1),
                None => None,
            };
            let ppr = style.child("w:pPr");
            let heading = by_name.or_else(|| ppr.and_then(outline_level)).map(|level| level.min(6));
            own_paragraph.insert(id, ParagraphStyle { heading, list: ppr.and_then(list_of) });
        }
        // What a style does not say itself, the style it is based on says.
        let chain = |id: &str| {
            let mut ids = vec![id.to_string()];
            while let Some(parent) = based_on.get(ids[ids.len() - 1].as_str()).filter(|_| ids.len() < MAX_STYLE_CHAIN) {
                ids.push(parent.to_string());
            }
            ids
        };
        let mut found = Styles::default();
        for id in own_paragraph.keys() {
            let chain = chain(id);
            let own = |get: fn(&ParagraphStyle) -> bool| chain.iter().filter_map(|i| own_paragraph.get(i.as_str())).find(|s| get(s));
            let style = ParagraphStyle {
                heading: own(|s| s.heading.is_some()).and_then(|s| s.heading),
                list: own(|s| s.list.is_some()).and_then(|s| s.list.clone()),
            };
            if style.heading.is_some() || style.list.is_some() {
                found.paragraph.insert(id.to_string(), style);
            }
        }
        for id in own_character.keys() {
            let chain = chain(id);
            let styles = || chain.iter().filter_map(|i| own_character.get(i.as_str()));
            let style = (styles().find_map(|s| s.0), styles().find_map(|s| s.1));
            if style != (None, None) {
                found.character.insert(id.to_string(), style);
            }
        }
        found
    }
}

/// Whether run properties switch a toggle such as `w:b` on or off; `None` when they
/// do not mention it.
fn toggle(properties: &Element, name: &str) -> Option<bool> {
    properties.child(name).map(|e| !matches!(e.attr("w:val"), Some("0" | "false" | "off" | "none")))
}

/// The list (`numId`) and level in paragraph properties. `numId` 0 means "no list".
fn list_of(ppr: &Element) -> Option<(String, usize)> {
    let num = ppr.child("w:numPr")?;
    let id = num.child("w:numId")?.attr("w:val")?;
    let level = num.child("w:ilvl").and_then(|l| l.attr("w:val")).and_then(|l| l.parse().ok()).unwrap_or(0);
    (id != "0").then(|| (id.to_string(), level))
}

/// `w:outlineLvl` 0 to 8 in paragraph properties, as heading level 1 to 6.
fn outline_level(ppr: &Element) -> Option<u8> {
    let level: u8 = ppr.child("w:outlineLvl")?.attr("w:val")?.parse().ok()?;
    (level < 9).then(|| (level + 1).min(6))
}

/// `(numId, level)` of every numbered (not bulleted) list level.
fn ordered_lists(numbering: &Element) -> HashMap<(String, usize), bool> {
    let mut formats: HashMap<&str, Vec<(usize, bool)>> = HashMap::new();
    for abstract_num in numbering.elements().filter(|e| e.name == "w:abstractNum") {
        let Some(id) = abstract_num.attr("w:abstractNumId") else { continue };
        let levels = abstract_num
            .elements()
            .filter(|l| l.name == "w:lvl")
            .filter_map(|l| {
                let level = l.attr("w:ilvl")?.parse().ok()?;
                let format = l.child("w:numFmt").and_then(|f| f.attr("w:val")).unwrap_or("decimal");
                Some((level, !matches!(format, "bullet" | "none")))
            })
            .collect();
        formats.insert(id, levels);
    }
    let mut ordered = HashMap::new();
    for num in numbering.elements().filter(|e| e.name == "w:num") {
        let (Some(id), Some(abstract_id)) = (num.attr("w:numId"), num.child("w:abstractNumId").and_then(|a| a.attr("w:val")))
        else {
            continue;
        };
        for (level, is_ordered) in formats.get(abstract_id).into_iter().flatten() {
            ordered.insert((id.to_string(), *level), *is_ordered);
        }
    }
    ordered
}

/// Fields nested deeper than this are not followed. Real ones nest two or three deep.
const MAX_OPEN_FIELDS: usize = 8;

/// A field (`HYPERLINK`, `PAGEREF`, …) that has begun and not ended.
struct Field {
    instruction: String,
    /// Between `separate` and `end`: the runs are the field's result, which is kept.
    in_result: bool,
}

struct Reader {
    styles: Styles,
    ordered: HashMap<(String, usize), bool>,
    /// Relationship id to URL, for hyperlinks.
    links: HashMap<String, String>,
    fields: Vec<Field>,
    blocks: Vec<Block>,
}

/// The formatting and link the runs below inherit.
#[derive(Clone, Default)]
struct Inherited {
    link: Option<String>,
}

impl Reader {
    /// Footnotes, endnotes and comments are parts of their own, with their own links;
    /// a field left open in the part before does not reach into this one.
    fn start_part(&mut self, links: HashMap<String, String>) {
        self.links = links;
        self.fields.clear();
    }

    /// Block-level content: paragraphs, tables, and containers of them.
    fn blocks(&mut self, parent: &Element, depth: usize) {
        for e in parent.elements() {
            match e.name.as_str() {
                "w:p" => self.paragraph(e),
                "w:tbl" => {
                    let rows = self.table(e);
                    if rows.iter().any(|r| r.iter().any(|c| !c.is_empty())) {
                        self.blocks.push(Block::Table(rows));
                    }
                }
                "w:del" | "w:moveFrom" | "w:sectPr" | "w:tblPr" | "w:tblGrid" => {}
                // Content controls, custom XML, insertions: what they wrap is content.
                _ if depth < xml::MAX_DEPTH => self.blocks(e, depth + 1),
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, p: &Element) {
        let ppr = p.child("w:pPr");
        let style = ppr
            .and_then(|p| p.child("w:pStyle"))
            .and_then(|s| s.attr("w:val"))
            .and_then(|s| self.styles.paragraph.get(s))
            .cloned()
            .unwrap_or_default();
        let heading = style.heading.or_else(|| ppr.and_then(outline_level));
        // The paragraph's own list wins over its style's; its own `numId` 0 takes it out.
        let own = ppr.filter(|p| p.child("w:numPr").is_some()).map(list_of);
        let list = own.unwrap_or(style.list).map(|(id, level)| {
            let ordered = self.ordered.get(&(id, level)).copied().unwrap_or(false);
            (level, ordered)
        });
        let mut spans = Vec::new();
        let mut boxes = Vec::new();
        self.inline(p, &Inherited::default(), &mut spans, &mut boxes, 0);
        self.blocks.push(match (heading, list) {
            (Some(level), _) => Block::Heading(level, spans),
            (None, Some((depth, ordered))) => Block::ListItem { depth, ordered, spans },
            (None, None) => Block::Paragraph(spans),
        });
        // A field's code does not run past its paragraph, nor does a link: a field left
        // open by a damaged file must not swallow or link the rest of the document.
        self.fields.retain(|f| f.in_result && hyperlink_target(&f.instruction).is_none());
        for text_box in boxes {
            self.blocks(text_box, 0);
        }
    }

    /// The runs of a paragraph, into `spans`. Text boxes found on the way go to `boxes`.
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
        for e in parent.elements() {
            match e.name.as_str() {
                "w:r" => self.run(e, inherited, spans, boxes),
                "w:hyperlink" => {
                    let link = e.attr("r:id").and_then(|id| self.links.get(id)).cloned();
                    self.inline(e, &Inherited { link: link.or_else(|| inherited.link.clone()) }, spans, boxes, depth + 1);
                }
                "w:fldSimple" => {
                    let link = e.attr("w:instr").and_then(hyperlink_target);
                    self.inline(e, &Inherited { link: link.or_else(|| inherited.link.clone()) }, spans, boxes, depth + 1);
                }
                "w:pPr" | "w:del" | "w:moveFrom" | "w:rPr" => {}
                "mc:AlternateContent" => {
                    // The same content twice, for new and old readers: one of them.
                    if let Some(choice) = e.child("mc:Choice").or_else(|| e.child("mc:Fallback")) {
                        self.inline(choice, inherited, spans, boxes, depth + 1);
                    }
                }
                "w:drawing" | "w:pict" | "w:object" => e.descendants("w:txbxContent", boxes),
                _ => self.inline(e, inherited, spans, boxes, depth + 1),
            }
        }
    }

    fn run<'a>(&mut self, run: &'a Element, inherited: &Inherited, spans: &mut Vec<Span>, boxes: &mut Vec<&'a Element>) {
        let properties = run.child("w:rPr");
        let style = properties
            .and_then(|p| p.child("w:rStyle"))
            .and_then(|s| s.attr("w:val"))
            .and_then(|s| self.styles.character.get(s))
            .copied()
            .unwrap_or_default();
        let bold = properties.and_then(|p| toggle(p, "w:b")).or(style.0).unwrap_or(false);
        let italic = properties.and_then(|p| toggle(p, "w:i")).or(style.1).unwrap_or(false);
        for e in run.elements() {
            let text = match e.name.as_str() {
                "w:fldChar" => {
                    match e.attr("w:fldCharType") {
                        Some("begin") if self.fields.len() < MAX_OPEN_FIELDS => {
                            self.fields.push(Field { instruction: String::new(), in_result: false });
                        }
                        Some("separate") => {
                            if let Some(field) = self.fields.last_mut() {
                                field.in_result = true;
                            }
                        }
                        Some("end") => {
                            self.fields.pop();
                        }
                        _ => {}
                    }
                    continue;
                }
                "w:instrText" => {
                    if let Some(field) = self.fields.last_mut() {
                        field.instruction.push_str(&e.text());
                    }
                    continue;
                }
                "w:footnoteReference" | "w:endnoteReference" => {
                    let prefix = if e.name == "w:endnoteReference" { "e" } else { "" };
                    if let Some(id) = e.attr("w:id") {
                        spans.push(Span::raw(format!("[^{prefix}{id}]")));
                    }
                    continue;
                }
                "mc:AlternateContent" => {
                    if let Some(choice) = e.child("mc:Choice").or_else(|| e.child("mc:Fallback")) {
                        choice.descendants("w:txbxContent", boxes);
                    }
                    continue;
                }
                "w:drawing" | "w:pict" | "w:object" => {
                    e.descendants("w:txbxContent", boxes);
                    continue;
                }
                "w:t" => e.text(),
                "w:tab" => " ".to_string(),
                "w:br" if matches!(e.attr("w:type"), Some("page" | "column")) => continue,
                "w:br" | "w:cr" => "\n".to_string(),
                "w:noBreakHyphen" => "-".to_string(),
                // A character by number. Symbol fonts use a private range that means
                // nothing without the font: those are dropped.
                "w:sym" => match e.attr("w:char").and_then(|c| u32::from_str_radix(c, 16).ok()).and_then(char::from_u32) {
                    Some(c) if !('\u{e000}'..='\u{f8ff}').contains(&c) && !c.is_control() => c.to_string(),
                    _ => continue,
                },
                _ => continue,
            };
            // Inside a field but before its result: this is the field's code.
            if self.fields.last().is_some_and(|f| !f.in_result) {
                continue;
            }
            let field_link = self.fields.iter().rev().find_map(|f| hyperlink_target(&f.instruction));
            spans.push(Span { text, bold, italic, link: inherited.link.clone().or(field_link), raw: false });
        }
    }

    /// Rows of cells. A cell's paragraphs (and those of a table inside it) become one line.
    fn table(&mut self, table: &Element) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        let mut found = Vec::new();
        table.descendants("w:tr", &mut found);
        for row in found {
            let mut cells = Vec::new();
            let mut row_cells = Vec::new();
            row.descendants("w:tc", &mut row_cells);
            for cell in row_cells {
                cells.push(self.flat_text(cell));
                // A cell merged over several columns: empty cells keep the rest in place.
                let span = cell.child("w:tcPr").and_then(|p| p.child("w:gridSpan")).and_then(|g| g.attr("w:val"));
                let span: usize = span.and_then(|s| s.parse().ok()).unwrap_or(1);
                cells.extend(std::iter::repeat_n(String::new(), span.clamp(1, 64) - 1));
            }
            rows.push(cells);
        }
        rows
    }

    /// Everything below `parent` as one line of inline Markdown: its paragraphs joined
    /// with spaces. For table cells, footnotes and comments.
    fn flat_text(&mut self, parent: &Element) -> String {
        let mut paragraphs = Vec::new();
        parent.descendants("w:p", &mut paragraphs);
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

/// The URL of a `HYPERLINK "url"` field instruction. A link to a bookmark (`\l`) has none.
fn hyperlink_target(instruction: &str) -> Option<String> {
    let rest = instruction.trim_start().strip_prefix("HYPERLINK")?.trim_start();
    if rest.starts_with('\\') {
        return None;
    }
    let url = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split_whitespace().next()?,
    };
    (!url.is_empty()).then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::zipfile::tests::{open, zip_of};
    use super::*;

    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

    fn docx(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
        let document = format!("<w:document {NS}><w:body>{body}</w:body></w:document>");
        let mut entries: Vec<(&str, &[u8])> = vec![("word/document.xml", document.as_bytes())];
        entries.extend(extra.iter().map(|(n, c)| (*n, c.as_bytes())));
        zip_of(&entries)
    }

    fn markdown(bytes: &[u8]) -> String {
        convert(&mut open(bytes).unwrap()).unwrap().markdown
    }

    #[test]
    fn headings_come_from_the_style_name_not_its_id() {
        let styles = format!(
            r#"<w:styles {NS}><w:style w:type="paragraph" w:styleId="Kop1"><w:name w:val="heading 1"/></w:style>
            <w:style w:type="paragraph" w:styleId="Titel"><w:name w:val="Title"/></w:style>
            <w:style w:type="paragraph" w:styleId="Sub"><w:name w:val="Tussenkop"/><w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="Lijst"><w:name w:val="List Bullet"/><w:pPr><w:numPr><w:numId w:val="3"/></w:numPr></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="Huis"><w:name w:val="Huisstijl kop"/><w:basedOn w:val="Eigen"/></w:style>
            <w:style w:type="paragraph" w:styleId="Eigen"><w:name w:val="Eigen kop"/><w:basedOn w:val="Kop1"/></w:style>
            <w:style w:type="paragraph" w:styleId="Lus"><w:name w:val="Lus"/><w:basedOn w:val="Lus"/></w:style>
            <w:style w:type="paragraph" w:styleId="Standaard"><w:name w:val="Normal"/></w:style></w:styles>"#
        );
        let p = |style: &str, text: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
        let body = [p("Titel", "Boek"), p("Kop1", "Een"), p("Sub", "Drie"), p("Standaard", "Tekst"), p("Onbekend", "Meer")].concat()
            + r#"<w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Direct</w:t></w:r></w:p>"#
            + &p("Huis", "Geërfd")
            + &p("Lus", "Lus")
            + &p("Lijst", "Punt")
            + r#"<w:p><w:pPr><w:pStyle w:val="Lijst"/><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:r><w:t>Geen punt</w:t></w:r></w:p>"#;
        assert_eq!(
            markdown(&docx(&body, &[("word/styles.xml", &styles)])),
            "# Boek\n\n# Een\n\n### Drie\n\nTekst\n\nMeer\n\n## Direct\n\n# Geërfd\n\nLus\n\n- Punt\n\nGeen punt\n"
        );
    }

    #[test]
    fn runs_keep_bold_italic_breaks_and_links() {
        let rels = r#"<Relationships><Relationship Id="rId7" Type="x/hyperlink" Target="https://example.com/ferry" TargetMode="External"/></Relationships>"#;
        let body = r#"<w:p><w:r><w:t xml:space="preserve">The </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>fer</w:t></w:r><w:r><w:rPr><w:b w:val="true"/></w:rPr><w:t>ry</w:t></w:r>
            <w:r><w:rPr><w:b w:val="0"/><w:i/></w:rPr><w:t xml:space="preserve"> was late</w:t></w:r><w:r><w:br/><w:t>2 * 3</w:t><w:tab/><w:t>x</w:t><w:noBreakHyphen/><w:t>y</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">See </w:t></w:r><w:hyperlink r:id="rId7"><w:r><w:t>the site</w:t></w:r></w:hyperlink><w:hyperlink w:anchor="top"><w:r><w:t xml:space="preserve"> or the top</w:t></w:r></w:hyperlink></w:p>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.org/x" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>field link</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> page </w:t></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
            <w:p><w:fldSimple w:instr=" HYPERLINK &quot;https://example.net&quot; "><w:r><w:t>simple</w:t></w:r></w:fldSimple><w:del><w:r><w:delText>gone</w:delText></w:r></w:del><w:ins><w:r><w:t xml:space="preserve"> added</w:t></w:r></w:ins></w:p>"#;
        assert_eq!(
            markdown(&docx(body, &[("word/_rels/document.xml.rels", rels)])),
            "The **ferry** *was late*\n2 \\* 3 x-y\n\nSee [the site](https://example.com/ferry) or the top\n\n\
             [field link](https://example.org/x) page 7\n\n[simple](https://example.net) added\n"
        );
    }

    #[test]
    fn lists_are_bulleted_or_numbered_by_their_definition() {
        let numbering = format!(
            r#"<w:numbering {NS}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/></w:lvl></w:abstractNum>
            <w:abstractNum w:abstractNumId="5"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
            <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="5"/></w:num></w:numbering>"#
        );
        let item = |id: &str, level: u8, text: &str| {
            format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
        };
        let body = [item("1", 0, "Bread"), item("1", 1, "Rye"), item("1", 0, "Cheese"), item("2", 0, "Board"), item("2", 0, "Arrive"), item("0", 0, "Not a list")].concat();
        assert_eq!(
            markdown(&docx(&body, &[("word/numbering.xml", &numbering)])),
            "- Bread\n    1. Rye\n- Cheese\n\n1. Board\n2. Arrive\n\nNot a list\n"
        );
    }

    #[test]
    fn tables_footnotes_comments_and_text_boxes() {
        let cell = |text: &str| format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
        let body = format!(
            r#"<w:tbl><w:tblPr/><w:tr>{}{}</w:tr><w:tr>{}<w:tc><w:p><w:r><w:t>09:00</w:t></w:r></w:p><w:p><w:r><w:t>a|b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:t>Text</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:endnoteReference w:id="1"/></w:r>
              <w:r><w:drawing><wp:inline><w:txbxContent><w:p><w:r><w:t>In a box</w:t></w:r></w:p></w:txbxContent></wp:inline></w:drawing></w:r></w:p>
            <w:sdt><w:sdtContent><w:p><w:r><w:t>In a content control</w:t></w:r></w:p></w:sdtContent></w:sdt><w:sectPr/>"#,
            cell("Day"),
            cell("Departure"),
            cell("Monday")
        );
        let footnotes = format!(
            r#"<w:footnotes {NS}><w:footnote w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
            <w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Says the </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>skipper</w:t></w:r></w:p></w:footnote></w:footnotes>"#
        );
        let endnotes = format!(r#"<w:endnotes {NS}><w:endnote w:id="1"><w:p><w:r><w:t>At the end</w:t></w:r></w:p></w:endnote></w:endnotes>"#);
        let comments = format!(
            r#"<w:comments {NS}><w:comment w:id="0" w:author="Jan"><w:p><w:r><w:t>Check this</w:t></w:r></w:p></w:comment><w:comment w:id="1"><w:p><w:r><w:t>No author</w:t></w:r></w:p></w:comment></w:comments>"#
        );
        let bytes = docx(&body, &[("word/footnotes.xml", &footnotes), ("word/endnotes.xml", &endnotes), ("word/comments.xml", &comments)]);
        assert_eq!(
            markdown(&bytes),
            "| Day | Departure |\n| --- | --- |\n| Monday | 09:00 a\\|b |\n\nText[^2][^e1]\n\nIn a box\n\nIn a content control\n\n\
             [^2]: Says the *skipper*\n\n[^e1]: At the end\n\n**Comments**\n\n- Jan: Check this\n- No author\n"
        );
    }

    #[test]
    fn character_styles_merged_cells_and_links_in_footnotes() {
        let styles = format!(
            r#"<w:styles {NS}><w:style w:type="character" w:styleId="Zwaar"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
            <w:style w:type="character" w:styleId="Nadruk"><w:name w:val="Intense"/><w:basedOn w:val="Zwaar"/><w:rPr><w:i/></w:rPr></w:style></w:styles>"#
        );
        let run = |properties: &str, text: &str| format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#);
        let body = format!(
            r#"<w:p>{}{}{}{}<w:r><w:sym w:font="Symbol" w:char="F0B7"/><w:sym w:char="03A9"/></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Both</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Last</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>TOC</w:instrText></w:r><w:r><w:t>lost with the field</w:t></w:r></w:p>
            <w:p><w:r><w:t>Still here</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
            run(r#"<w:rStyle w:val="Zwaar"/>"#, "strong "),
            run(r#"<w:rStyle w:val="Nadruk"/>"#, "both "),
            run(r#"<w:rStyle w:val="Zwaar"/><w:b w:val="0"/>"#, "switched off "),
            run(r#"<w:rStyle w:val="Onbekend"/>"#, "plain "),
        );
        let footnotes = format!(
            r#"<w:footnotes {NS}><w:footnote w:id="1"><w:p><w:hyperlink r:id="rId1"><w:r><w:t>the source</w:t></w:r></w:hyperlink></w:p></w:footnote></w:footnotes>"#
        );
        let body_rels = r#"<Relationships><Relationship Id="rId1" Type="x/hyperlink" Target="https://example.com/wrong" TargetMode="External"/></Relationships>"#;
        let note_rels = r#"<Relationships><Relationship Id="rId1" Type="x/hyperlink" Target="https://example.com/source" TargetMode="External"/></Relationships>"#;
        let bytes = docx(
            &body,
            &[
                ("word/styles.xml", &styles),
                ("word/footnotes.xml", &footnotes),
                ("word/_rels/document.xml.rels", body_rels),
                ("word/_rels/footnotes.xml.rels", note_rels),
                // Damaged, and not needed for the text.
                ("word/numbering.xml", "<w:numbering><w:num>"),
                ("word/comments.xml", "not xml at all"),
            ],
        );
        assert_eq!(
            markdown(&bytes),
            "**strong** ***both*** switched off plain Ω\n\n| Both |  | Last |\n| --- | --- | --- |\n| a | b | c |\n\nStill here[^1]\n\n[^1]: [the source](https://example.com/source)\n"
        );
    }

    #[test]
    fn the_created_date_and_a_renamed_main_part_are_found() {
        let core = r#"<cp:coreProperties><dcterms:created xsi:type="dcterms:W3CDTF">2004-03-12T10:15:00Z</dcterms:created></cp:coreProperties>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/officeDocument" Target="/word/document2.xml"/></Relationships>"#;
        let document = format!("<w:document {NS}><w:body><w:p><w:r><w:t>Renamed</w:t></w:r></w:p></w:body></w:document>");
        let bytes = zip_of(&[
            ("[Content_Types].xml", b"<Types/>"),
            ("_rels/.rels", rels.as_bytes()),
            ("word/document2.xml", document.as_bytes()),
            ("docProps/core.xml", core.as_bytes()),
        ]);
        let mut zip = open(&bytes).unwrap();
        assert!(is_docx(&mut zip));
        let doc = convert(&mut zip).unwrap();
        assert_eq!(doc.markdown, "Renamed\n");
        assert_eq!(doc.created_at, Some(1_079_086_500_000));
        assert!(!is_docx(&mut open(&zip_of(&[("content.xml", b"<x/>")])).unwrap()));
        let sheet_rels = br#"<Relationships><Relationship Id="rId1" Type="http://x/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
        let sheet = zip_of(&[("_rels/.rels", sheet_rels), ("xl/workbook.xml", b"<workbook/>")]);
        assert!(!is_docx(&mut open(&sheet).unwrap()), "a spreadsheet is not a Word document");
    }

    #[test]
    fn damaged_parts_are_errors_not_panics() {
        let bytes = zip_of(&[("word/document.xml", b"<w:document><w:body><w:p>")]);
        assert!(convert(&mut open(&bytes).unwrap()).unwrap_err().starts_with("damaged XML"));
        // Every prefix of a real document part: an error or a document.
        let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="x"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:fldChar w:fldCharType="end"/><w:t>a</w:t></w:r></w:p><w:tbl><w:tr><w:tc/></w:tr></w:tbl>"#;
        let document = format!("<w:document {NS}><w:body>{body}</w:body></w:document>");
        for end in 0..document.len() {
            if document.is_char_boundary(end) {
                let bytes = zip_of(&[("word/document.xml", document[..end].as_bytes())]);
                let _ = convert(&mut open(&bytes).unwrap());
            }
        }
        assert_eq!(markdown(&docx(body, &[])), "- a\n");
    }
}
