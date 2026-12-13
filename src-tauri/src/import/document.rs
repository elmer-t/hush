//! What a converted document (Word, OpenDocument, …) is made of, and how it is written
//! as Markdown. The format readers build [`Block`]s; this module is the only one that
//! knows what the Markdown looks like.

/// A converted document, ready to become a note.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Document {
    /// The note text, as Markdown.
    pub markdown: String,
    /// When the document says it was created, in ms since the epoch.
    pub created_at: Option<i64>,
    pub warnings: Vec<String>,
    /// A title the document gives itself, for when the file name says nothing.
    pub title: Option<String>,
    /// Frontmatter fields for the note, such as a message's subject and sender.
    pub fields: Vec<(&'static str, String)>,
    /// Whether `fields` and `created_at` go before what an import rule finds in the
    /// text: true for a message, whose headers say who wrote it and when.
    pub fields_win: bool,
}

/// Why a reader gave no document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The file could not be parsed: damaged, or not the format it was taken for. Its
    /// name may be wrong, so the importer tries it as raw text before giving up.
    Damaged(String),
    /// A real file of the format, turned down on purpose: protected, too large, or
    /// nothing in it to import. A correct answer, so no text is tried.
    Refused(String),
}

impl Failure {
    pub fn reason(&self) -> &str {
        match self {
            Failure::Damaged(reason) | Failure::Refused(reason) => reason,
        }
    }

    pub fn into_reason(self) -> String {
        match self {
            Failure::Damaged(reason) | Failure::Refused(reason) => reason,
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

/// A stretch of text with one formatting.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub link: Option<String>,
    /// Already Markdown (a footnote mark): written as it is.
    pub raw: bool,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }

    pub fn raw(text: impl Into<String>) -> Self {
        Self { text: text.into(), raw: true, ..Default::default() }
    }

    fn same_format(&self, other: &Span) -> bool {
        (self.bold, self.italic, self.raw, &self.link) == (other.bold, other.italic, other.raw, &other.link)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Level 1 to 6.
    Heading(u8, Vec<Span>),
    Paragraph(Vec<Span>),
    /// `depth` 0 is the outermost list.
    ListItem { depth: usize, ordered: bool, spans: Vec<Span> },
    /// Rows of cells, each cell already inline Markdown. The first row is the header.
    Table(Vec<Vec<String>>),
    /// `[^label]: text`, with the text already inline Markdown.
    Footnote(String, String),
}

/// Lists nested deeper than this are drawn at this depth.
const MAX_LIST_DEPTH: usize = 8;

/// The blocks as Markdown: blank lines between blocks, none between the items of a list.
pub fn render(blocks: &[Block]) -> String {
    let mut out = String::new();
    // The next number of the ordered list at each depth.
    let mut numbers = [0usize; MAX_LIST_DEPTH + 1];
    let mut in_list = false;
    // Whether the last outermost item was numbered: a change of kind is a new list.
    let mut last_ordered = false;
    for block in blocks {
        let mut new_list = false;
        let (text, is_item) = match block {
            Block::Heading(level, spans) => {
                let text = one_line(&inline(spans));
                (if text.is_empty() { text } else { format!("{} {text}", "#".repeat((*level).clamp(1, 6) as usize)) }, false)
            }
            Block::Paragraph(spans) => (escape_line_starts(&inline(spans)), false),
            Block::ListItem { depth, ordered, spans } => {
                let depth = (*depth).min(MAX_LIST_DEPTH);
                if depth == 0 {
                    new_list = in_list && *ordered != last_ordered;
                    last_ordered = *ordered;
                }
                if !in_list || new_list {
                    numbers = [0; MAX_LIST_DEPTH + 1];
                }
                numbers[depth + 1..].fill(0);
                let marker = if *ordered {
                    numbers[depth] += 1;
                    format!("{}.", numbers[depth])
                } else {
                    numbers[depth] = 0;
                    "-".to_string()
                };
                (format!("{}{marker} {}", "    ".repeat(depth), one_line(&inline(spans))), true)
            }
            Block::Table(rows) => (table(rows), false),
            Block::Footnote(label, text) => (format!("[^{label}]: {}", one_line(text)), false),
        };
        if text.trim().is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str(if is_item && in_list && !new_list { "\n" } else { "\n\n" });
        }
        out.push_str(&text);
        in_list = is_item;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Spans as inline Markdown. Neighbours with the same formatting are joined first, so
/// a word that Word split over three runs gets one pair of markers.
pub fn inline(spans: &[Span]) -> String {
    let mut merged: Vec<Span> = Vec::new();
    for span in spans.iter().filter(|s| !s.text.is_empty()) {
        match merged.last_mut() {
            Some(last) if last.same_format(span) => last.text.push_str(&span.text),
            _ => merged.push(span.clone()),
        }
    }
    let mut out = String::new();
    for span in &merged {
        if span.raw {
            out.push_str(&span.text);
            continue;
        }
        // Markers must touch the text: the spaces around it go outside them.
        let text = span.text.as_str();
        let core = text.trim();
        if core.is_empty() {
            out.push_str(text);
            continue;
        }
        let lead = &text[..text.len() - text.trim_start().len()];
        let trail = &text[text.trim_end().len()..];
        let marker = match (span.bold, span.italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            (false, false) => "",
        };
        let mut body = format!("{marker}{}{marker}", escape(core));
        if let Some(url) = span.link.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            let url: String = url.chars().filter(|c| !c.is_control()).collect();
            let target = if url.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>')) {
                format!("<{}>", url.replace(['<', '>'], ""))
            } else {
                url
            };
            body = format!("[{}]({target})", body.replace(']', "\\]"));
        }
        out.push_str(lead);
        out.push_str(&body);
        out.push_str(trail);
    }
    out.trim().to_string()
}

/// Escapes what would otherwise be read as Markdown in running text: emphasis and code
/// marks, a tag-like `<`, and `[[`, which would become a link to a note.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        let next = chars.peek().copied().unwrap_or(' ');
        let special = match c {
            '*' | '`' | '\\' => true,
            // Only at the edge of a word: `snake_case` stays as it is.
            '_' => !previous.is_alphanumeric() || !next.is_alphanumeric(),
            '<' => next.is_ascii_alphabetic() || matches!(next, '/' | '!'),
            '[' => next == '[',
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        previous = c;
    }
    out
}

/// A paragraph may hold line breaks. A line that would start a heading, quote, list or
/// code fence by accident gets a backslash.
fn escape_line_starts(text: &str) -> String {
    text.lines().map(escape_line_start).collect::<Vec<_>>().join("\n")
}

fn escape_line_start(line: &str) -> String {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    let after_digits = &trimmed[digits..];
    let starts_block = trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with("---")
        || trimmed.starts_with("===")
        || trimmed.starts_with("~~~")
        || ["- ", "+ "].iter().any(|m| trimmed.starts_with(m))
        // Alone on a line, these underline the line above into a heading.
        || (!trimmed.is_empty() && (trimmed.chars().all(|c| c == '=') || trimmed.chars().all(|c| c == '-')))
        || (digits > 0 && digits < 10 && (after_digits.starts_with(". ") || after_digits.starts_with(") ")));
    if !starts_block {
        return trimmed.to_string();
    }
    if digits > 0 {
        // `3\. text`: the backslash goes before the dot.
        return format!("{}\\{after_digits}", &trimmed[..digits]);
    }
    format!("\\{trimmed}")
}

/// Line breaks become spaces: headings, list items and table cells are one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return String::new();
    }
    let line = |cells: &[String]| {
        let mut out = String::from("|");
        for i in 0..columns {
            let cell = cells.get(i).map(|c| one_line(c).replace('|', "\\|")).unwrap_or_default();
            out.push_str(&format!(" {cell} |"));
        }
        out
    };
    let mut out = Vec::with_capacity(rows.len() + 1);
    for (i, row) in rows.iter().enumerate() {
        out.push(line(row));
        if i == 0 {
            out.push(format!("|{}", " --- |".repeat(columns)));
        }
    }
    out.join("\n")
}

/// A date as documents store it (`2004-03-12T10:15:00Z`, with or without zone or time),
/// in ms since the epoch. Years before 1980 are refused: they are unset fields.
pub fn parse_document_date(text: &str) -> Option<i64> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime};
    let text = text.trim();
    let ms = DateTime::parse_from_rfc3339(text)
        .map(|d| d.timestamp_millis())
        .ok()
        .or_else(|| {
            let end = text.find(['.', '+', 'Z']).unwrap_or(text.len());
            NaiveDateTime::parse_from_str(&text[..end], "%Y-%m-%dT%H:%M:%S").ok().map(|d| d.and_utc().timestamp_millis())
        })
        .or_else(|| {
            let day = text.get(..10)?;
            NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0).map(|d| d.and_utc().timestamp_millis())
        })?;
    // 1980-01-01.
    (ms >= 315_532_800_000).then_some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(text: &str) -> Span {
        Span { text: text.into(), bold: true, ..Default::default() }
    }

    #[test]
    fn blocks_are_written_as_markdown() {
        let item = |depth, ordered, text: &str| Block::ListItem { depth, ordered, spans: vec![Span::plain(text)] };
        let blocks = vec![
            Block::Heading(1, vec![Span::plain("Ferry notes")]),
            Block::Paragraph(vec![Span::plain("The ferry was "), bold("late"), Span::plain(" again.")]),
            Block::Paragraph(vec![]),
            item(0, false, "Bread"),
            item(0, false, "Cheese"),
            item(1, false, "Old Gouda"),
            item(0, true, "Board"),
            item(0, true, "Arrive"),
            item(1, true, "Walk"),
            item(0, true, "Sleep"),
            Block::Heading(9, vec![Span::plain("Deep")]),
            Block::Table(vec![vec!["Day".into(), "Time".into()], vec!["Mon | Tue".into()], vec![]]),
            Block::Footnote("1".into(), "A note\nover two lines.".into()),
        ];
        assert_eq!(
            render(&blocks),
            "# Ferry notes\n\nThe ferry was **late** again.\n\n- Bread\n- Cheese\n    - Old Gouda\n\n1. Board\n2. Arrive\n    1. Walk\n3. Sleep\n\n\
             ###### Deep\n\n| Day | Time |\n| --- | --- |\n| Mon \\| Tue |  |\n|  |  |\n\n[^1]: A note over two lines.\n"
        );
        assert_eq!(render(&[]), "");
    }

    #[test]
    fn a_new_list_starts_numbering_again() {
        let item = |text: &str| Block::ListItem { depth: 0, ordered: true, spans: vec![Span::plain(text)] };
        let blocks = vec![item("a"), item("b"), Block::Paragraph(vec![Span::plain("between")]), item("c")];
        assert_eq!(render(&blocks), "1. a\n2. b\n\nbetween\n\n1. c\n");
    }

    #[test]
    fn runs_with_the_same_formatting_are_joined() {
        let spans = [bold("Vlie"), bold("land "), Span::plain("is "), Span { italic: true, ..bold("far ") }, Span::plain("")];
        assert_eq!(inline(&spans), "**Vlieland** is ***far***");
        let link = Span { link: Some("https://example.com/a b".into()), ..Span::plain("the site") };
        assert_eq!(inline(&[Span::plain("See "), link, Span::raw("[^2]")]), "See [the site](<https://example.com/a b>)[^2]");
        assert_eq!(inline(&[Span::plain("   ")]), "");
        let odd = Span { link: Some("https://example.com/a\nb\tc".into()), ..Span::plain("see [1]") };
        assert_eq!(inline(&[odd]), "[see [1\\]](https://example.com/abc)");
    }

    #[test]
    fn text_that_looks_like_markdown_is_escaped() {
        assert_eq!(escape("2 * 3 and `code` and a\\b"), "2 \\* 3 and \\`code\\` and a\\\\b");
        assert_eq!(escape("snake_case but _emphasis_"), "snake_case but \\_emphasis\\_");
        assert_eq!(escape("a < b, <b>, </i>, [[link]] [1]"), "a < b, \\<b>, \\</i>, \\[[link]] [1]");
        assert_eq!(
            render(&[Block::Paragraph(vec![Span::plain("# not a heading\n1. not a list\n- nor this\n> or this\nplain\n==\n-")])]),
            "\\# not a heading\n1\\. not a list\n\\- nor this\n\\> or this\nplain\n\\==\n\\-\n"
        );
    }

    #[test]
    fn document_dates() {
        assert_eq!(parse_document_date("2004-03-12T10:15:00Z"), Some(1_079_086_500_000));
        assert_eq!(parse_document_date("2004-03-12T11:15:00+01:00"), Some(1_079_086_500_000));
        assert_eq!(parse_document_date("2004-03-12T10:15:00.123456789"), Some(1_079_086_500_000));
        assert_eq!(parse_document_date("2004-03-12"), Some(1_079_049_600_000));
        assert_eq!(parse_document_date("1601-01-01T00:00:00Z"), None);
        assert_eq!(parse_document_date("yesterday"), None);
        assert_eq!(parse_document_date(""), None);
    }
}
