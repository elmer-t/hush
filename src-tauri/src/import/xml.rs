//! A small XML tree for the document formats that keep their text in XML (`.docx`,
//! `.odt`, `.epub`). Names keep their prefix as written (`w:p`, `text:h`): these formats
//! are always written with the same prefixes, so namespaces are not resolved.

use quick_xml::{Reader, XmlVersion};
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};

use super::zipfile::Archive;

/// Elements nested deeper than this are refused. The tree is walked by recursion on a
/// worker thread's stack, and a stack overflow would close the app.
pub const MAX_DEPTH: usize = 200;

/// A tree with more elements and pieces of text than this is refused: each costs far
/// more memory than its bytes in the file, and running out of memory closes the app.
pub const MAX_NODES: usize = 2_000_000;
/// The most one XML part of a zipped document may unpack to. A document's text is a
/// fraction of its XML.
pub const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;

/// One XML part of a zipped document as a tree; `None` when the zip has no such part.
pub fn read_part<R: std::io::Read + std::io::Seek>(zip: &mut Archive<R>, name: &str) -> Result<Option<Element>, String> {
    match zip.read_optional(name, MAX_PART_BYTES).map_err(|e| e.to_string())? {
        Some(bytes) => parse(&String::from_utf8_lossy(&bytes)).map(Some),
        None => Ok(None),
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The child elements, without the text between them.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// The first element with this name anywhere below, in document order.
    pub fn descendant(&self, name: &str) -> Option<&Element> {
        self.elements().find_map(|e| if e.name == name { Some(e) } else { e.descendant(name) })
    }

    /// Every element with this name below, in document order. Does not look inside a match.
    pub fn descendants<'a>(&'a self, name: &str, found: &mut Vec<&'a Element>) {
        for e in self.elements() {
            if e.name == name {
                found.push(e);
            } else {
                e.descendants(name, found);
            }
        }
    }

    /// All the text below this element, in document order.
    pub fn text(&self) -> String {
        fn collect(e: &Element, out: &mut String) {
            for n in &e.children {
                match n {
                    Node::Text(t) => out.push_str(t),
                    Node::Element(e) => collect(e, out),
                }
            }
        }
        let mut out = String::new();
        collect(self, &mut out);
        out
    }
}

/// Parses a whole XML document into its root element. Comments, processing instructions
/// and the doctype are dropped; an unknown entity is kept as written (`&name;`).
pub fn parse(xml: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(xml);
    // Above the root sits a nameless element that collects it.
    let mut open: Vec<Element> = vec![Element::default()];
    let mut nodes = 0usize;
    loop {
        let event = reader.read_event().map_err(|e| format!("damaged XML: {e}"))?;
        nodes += 1;
        if nodes > MAX_NODES {
            return Err("XML too large to read".into());
        }
        match event {
            Event::Start(start) => {
                if open.len() > MAX_DEPTH {
                    return Err("XML nested too deeply".into());
                }
                open.push(element(&start));
            }
            Event::Empty(start) => push(&mut open, Node::Element(element(&start))),
            Event::End(_) => {
                // The reader has checked that the names match.
                if open.len() < 2 {
                    return Err("damaged XML: unexpected closing tag".into());
                }
                let done = open.pop().unwrap_or_default();
                push(&mut open, Node::Element(done));
            }
            Event::Text(text) => push_text(&mut open, &text.xml10_content()),
            Event::CData(data) => push_text(&mut open, &data.xml10_content()),
            Event::GeneralRef(entity) => {
                let name = entity.xml10_content();
                match entity.resolve_char_ref() {
                    Ok(Some(c)) => push_text(&mut open, c.encode_utf8(&mut [0; 4])),
                    _ => match resolve_predefined_entity(&name).or_else(|| html_entity(&name)) {
                        Some(text) => push_text(&mut open, text),
                        None => push_text(&mut open, &format!("&{name};")),
                    },
                }
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if open.len() != 1 {
        return Err("damaged XML: it ends inside an element".into());
    }
    let top = open.pop().unwrap_or_default();
    top.children
        .into_iter()
        .find_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
        .ok_or_else(|| "damaged XML: no root element".to_string())
}

fn element(start: &BytesStart) -> Element {
    let attributes = start
        .attributes()
        .with_checks(false)
        .flatten()
        .map(|a| {
            let value = a.normalized_value(XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_else(|_| a.value.to_string());
            (a.key.0.to_string(), value)
        })
        .collect();
    Element { name: start.name().0.to_string(), attributes, children: Vec::new() }
}

fn push(open: &mut [Element], node: Node) {
    if let Some(parent) = open.last_mut() {
        parent.children.push(node);
    }
}

fn push_text(open: &mut [Element], text: &str) {
    let Some(parent) = open.last_mut() else { return };
    match parent.children.last_mut() {
        Some(Node::Text(t)) => t.push_str(text),
        _ => parent.children.push(Node::Text(text.to_string())),
    }
}

/// The named entities XHTML books use besides XML's own five.
fn html_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "nbsp" => "\u{a0}",
        "ndash" => "–",
        "mdash" => "—",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "hellip" => "…",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "laquo" => "«",
        "raquo" => "»",
        "shy" => "",
        "eacute" => "é",
        "egrave" => "è",
        "euml" => "ë",
        "iuml" => "ï",
        "ouml" => "ö",
        "uuml" => "ü",
        "auml" => "ä",
        "agrave" => "à",
        "ccedil" => "ç",
        "euro" => "€",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_becomes_a_tree() {
        let root = parse(
            r#"<?xml version="1.0"?><!-- c --><a:doc x="1 &amp; 2"><a:p>one &lt;two&gt; &#233;<b/>three</a:p><![CDATA[<raw>]]><a:p/></a:doc>"#,
        )
        .unwrap();
        assert_eq!(root.name, "a:doc");
        assert_eq!(root.attr("x"), Some("1 & 2"));
        assert_eq!(root.elements().count(), 2);
        let p = root.child("a:p").unwrap();
        assert_eq!(p.text(), "one <two> éthree");
        assert_eq!(p.children.len(), 3, "text around an element stays in order");
        assert_eq!(root.text(), "one <two> éthree<raw>");
        assert!(root.descendant("b").is_some() && root.descendant("c").is_none());
        let mut found = Vec::new();
        root.descendants("a:p", &mut found);
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn entities_outside_xml_are_resolved_or_kept() {
        let root = parse("<p>caf&eacute;&nbsp;&mdash; &unknown;</p>").unwrap();
        assert_eq!(root.text(), "café\u{a0}— &unknown;");
    }

    #[test]
    fn damaged_xml_is_an_error_not_a_panic() {
        for bad in ["", "plain text", "<a><b></a>", "<a>", "</a>", "<a b=></a", "<a>\u{0}<", "<<<>>>"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        let deep = "<a>".repeat(MAX_DEPTH + 5);
        assert_eq!(parse(&deep).unwrap_err(), "XML nested too deeply");
        let wide = format!("<r>{}</r>", "<a/>".repeat(MAX_NODES));
        assert_eq!(parse(&wide).unwrap_err(), "XML too large to read");
        // Truncated anywhere: an error or a tree, never a panic.
        let xml = r#"<w:p a="1"><w:r>text &amp; more</w:r><![CDATA[x]]></w:p>"#;
        for end in 0..xml.len() {
            let _ = parse(&xml[..end]);
        }
    }
}
