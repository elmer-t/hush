//! A book as a folder of chapter notes. A format reader (EPUB, …) gives the chapters
//! in reading order; this module decides what the notes are called, which short
//! pieces are joined, and how links between chapters are written.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::document::Document;
use super::rules::CompiledRule;
use super::{Entry, MAX_TEXT_BYTES, PrepareError, Route, Source, finish, sanitize_title, says_nothing};

/// A piece with fewer letters and digits than this (a cover, a title page, a
/// dedication) is no note of its own: it goes in front of the chapter after it.
const SHORT_CHARS: usize = 400;
/// The longest chapter title used in a note title.
const MAX_TITLE_CHARS: usize = 100;

/// Tags nested deeper than this in a chapter are not converted: the HTML converter
/// walks the tree by recursion, and a stack overflow would close the app.
pub const MAX_HTML_NESTING: usize = 200;
/// The longest value of a frontmatter field. It is written on every chapter.
pub const MAX_FIELD_CHARS: usize = 300;

/// A field value of at most [`MAX_FIELD_CHARS`] characters.
pub fn cut(value: &str) -> String {
    if value.chars().count() <= MAX_FIELD_CHARS {
        return value.to_string();
    }
    value.chars().take(MAX_FIELD_CHARS).collect::<String>().trim_end().to_string() + "…"
}

/// How deep the tags of `html` are nested, counted as a browser would not: every
/// opening tag that is not closed counts, so the result is never too low.
pub fn nesting(html: &str) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let bytes = html.as_bytes();
    for (i, _) in html.match_indices('<') {
        match bytes.get(i + 1) {
            Some(b'/') => depth = depth.saturating_sub(1),
            Some(c) if c.is_ascii_alphabetic() => {
                let end = html[i..].find('>').map_or(html.len(), |e| i + e);
                let name: String = html[i + 1..end].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
                let void = matches!(name.as_str(), "br" | "hr" | "img" | "meta" | "link" | "input" | "col" | "area" | "base" | "wbr");
                if !void && !html[..end].ends_with('/') {
                    depth += 1;
                    deepest = deepest.max(depth);
                }
            }
            _ => {}
        }
    }
    deepest
}

/// A book as its reader found it.
#[derive(Debug, Default)]
pub struct Book {
    /// The title the book gives itself.
    pub title: Option<String>,
    /// Frontmatter fields for every chapter note: `book`, `author`, ….
    pub fields: Vec<(&'static str, String)>,
    /// In reading order.
    pub chapters: Vec<Chapter>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Chapter {
    /// From the table of contents; without one the first heading is used.
    pub title: Option<String>,
    /// A link to another chapter is written as [`chapter_link`].
    pub markdown: String,
}

/// The Markdown link target for chapter `index` of [`Book::chapters`], for readers to
/// write and [`entries`] to turn into a wikilink.
/// The most chapters one book may have.
pub const MAX_CHAPTERS: usize = 10_000;

static IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\[\]]*\]\([^()]*\)").unwrap());
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

/// `text` without its images, which are not imported.
pub fn without_images(text: &str) -> std::borrow::Cow<'_, str> {
    IMAGE.replace_all(text, "")
}

/// `text` with at most one blank line in a row: where an image stood.
pub fn single_blank_lines(text: &str) -> String {
    BLANK_LINES.replace_all(text, "\n\n").into_owned()
}

/// `markdown` with `rewrite` applied to everything outside its code blocks. Those
/// stay as they are: a book about Markdown shows links and images as text.
pub fn outside_code(markdown: &str, rewrite: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut code = false;
    for piece in markdown.split_inclusive("```") {
        let (text, fence) = piece.strip_suffix("```").map_or((piece, ""), |text| (text, "```"));
        if code { out.push_str(text) } else { out.push_str(&rewrite(text)) }
        out.push_str(fence);
        code ^= !fence.is_empty();
    }
    out
}

pub fn chapter_link(index: usize) -> String {
    format!("chapter:{index}")
}

static CHAPTER_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[((?:[^\[\]]|\[[^\[\]]*\])*)\]\(chapter:(\d+)\)").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{1,6}[ \t]+(.+?)[ \t#]*$").unwrap());

/// The notes of the book at `rel`: one per chapter, in a folder named after the book
/// file, titled with a number so they sort in reading order. A book that is one
/// chapter is one note named after the book file, without a folder. One entry for the
/// book when it has no text. `extension` is the book's format (`epub`), whatever the file
/// is called: the report lists a chapter as `<folder>/<title>.<extension>`. `route` is
/// the reader that read the book and `origin` the book file after the archives it is
/// in: every chapter note names them.
pub fn entries(
    rel: &Path,
    extension: &str,
    route: Route,
    origin: &[String],
    book: Book,
    modified: i64,
    rules: &[CompiledRule],
) -> Vec<Entry> {
    let from = (route, origin);
    let groups = groups(&book.chapters);
    if groups.is_empty() {
        return vec![Entry { rel: rel.to_path_buf(), result: Err(PrepareError::Unreadable("no text in the book".into())) }];
    }
    if let [only] = groups.as_slice() {
        let text: Vec<&str> = only.chapters.iter().map(|&c| book.chapters[c].markdown.trim()).filter(|t| !t.is_empty()).collect();
        // Every link in it leads to the note itself.
        let markdown = CHAPTER_LINK.replace_all(&text.join("\n\n"), "$1").into_owned();
        return vec![chapter_note(rel, from, markdown, book.title.clone(), book.fields, book.warnings, modified, rules)];
    }
    let mut unused = Vec::new();
    // `12345.epub` says less than the title inside it.
    let stem = rel.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder_name = match &book.title {
        Some(title) if says_nothing(&stem) => title,
        _ => &stem,
    };
    // The folder is part of every link to a chapter, so it holds no `[`, `|` or `#`
    // either. No `:`: after one letter it would read as a drive on Windows when the
    // name is joined to a path.
    let folder_name = sanitize_title(folder_name, &mut unused).replace(':', " -");
    let folder = rel.with_file_name(&folder_name);

    let width = groups.len().to_string().len().max(2);
    let names: Vec<String> = groups
        .iter()
        .enumerate()
        .map(|(n, group)| {
            let title = group_title(&book, group).unwrap_or_else(|| book.title.clone().unwrap_or_else(|| folder_name.clone()));
            let name = sanitize_title(&format!("{:0width$} {title}", n + 1), &mut unused);
            // A link target that ends in `.md` is read as a file name and loses it.
            match name.len().checked_sub(3).filter(|&at| name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".md")) {
                Some(at) => format!("{} md", &name[..at]),
                None => name,
            }
        })
        .collect();
    // Which note each chapter ended up in.
    let mut note_of = vec![usize::MAX; book.chapters.len()];
    for (n, group) in groups.iter().enumerate() {
        for &chapter in &group.chapters {
            note_of[chapter] = n;
        }
    }

    let mut warnings = Some(book.warnings);
    groups
        .iter()
        .enumerate()
        .map(|(n, group)| {
            let text: Vec<&str> =
                group.chapters.iter().map(|&c| book.chapters[c].markdown.trim()).filter(|t| !t.is_empty()).collect();
            let text = text.join("\n\n");
            let markdown = CHAPTER_LINK.replace_all(&text, |found: &regex::Captures| {
                // On one line and without what would end the link early.
                let label = found[1].replace('|', "/").replace('[', "(").replace(']', ")");
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                match found[2].parse::<usize>().ok().and_then(|c| note_of.get(c)) {
                    // To this note itself, or to a piece that is in no note: the words stay.
                    Some(&target) if target != n && target != usize::MAX => {
                        let to = format!("{folder_name}/{}", names[target]);
                        if label.is_empty() { format!("[[{to}]]") } else { format!("[[{to}|{label}]]") }
                    }
                    _ => found[1].to_string(),
                }
            });
            let entry_rel = folder.join(format!("{}.{extension}", names[n]));
            // What the reader had to say about the whole book, once.
            let warnings = warnings.take().unwrap_or_default();
            chapter_note(&entry_rel, from, markdown.into_owned(), None, book.fields.clone(), warnings, modified, rules)
        })
        .collect()
}

/// The note for one chapter, or for a book that is one. `title` is used when the
/// name of `rel` says nothing. `from` is the book's route and origin.
#[allow(clippy::too_many_arguments)]
fn chapter_note(
    rel: &Path,
    (route, origin): (Route, &[String]),
    markdown: String,
    title: Option<String>,
    fields: Vec<(&'static str, String)>,
    warnings: Vec<String>,
    modified: i64,
    rules: &[CompiledRule],
) -> Entry {
    if markdown.len() as u64 > MAX_TEXT_BYTES {
        return Entry { rel: rel.to_path_buf(), result: Err(PrepareError::TooLarge(markdown.len() as u64)) };
    }
    // The book knows its author better than a rule that reads the text.
    let document = Document { markdown, title, fields, fields_win: true, warnings, ..Default::default() };
    Entry { rel: rel.to_path_buf(), result: Ok(finish(rel, origin, modified, rules, Source::Document(route, document))) }
}

/// Chapters that become one note: the short pieces before a chapter, and the chapter.
struct Group {
    chapters: Vec<usize>,
    /// The chapter the note is named after.
    main: usize,
}

fn groups(chapters: &[Chapter]) -> Vec<Group> {
    let weight = |c: &Chapter| c.markdown.chars().filter(|c| c.is_alphanumeric()).take(SHORT_CHARS).count();
    let mut groups: Vec<Group> = Vec::new();
    let mut short: Vec<usize> = Vec::new();
    for (i, chapter) in chapters.iter().enumerate() {
        let weight = weight(chapter);
        if weight >= SHORT_CHARS {
            let mut members = std::mem::take(&mut short);
            members.push(i);
            groups.push(Group { chapters: members, main: i });
        } else if weight > 0 {
            short.push(i);
        }
    }
    // Short pieces at the end (a colophon) go with the last chapter; a book of short
    // pieces only is one note.
    match (groups.last_mut(), short.first().copied()) {
        (Some(last), _) => last.chapters.extend(short),
        (None, Some(first)) => groups.push(Group { chapters: short, main: first }),
        (None, None) => {}
    }
    groups
}

/// The table of contents' title of the chapter, else its first heading, else those of
/// the pieces joined to it.
fn group_title(book: &Book, group: &Group) -> Option<String> {
    let of = |c: usize| {
        let chapter = &book.chapters[c];
        let heading = || HEADING.captures(&chapter.markdown).map(|h| plain(&h[1]));
        chapter.title.as_deref().map(plain).filter(|t| !t.is_empty()).or_else(heading).filter(|t| !t.is_empty())
    };
    of(group.main).or_else(|| group.chapters.iter().find_map(|&c| of(c)))
}

/// A heading without its Markdown marks, on one line, cut to [`MAX_TITLE_CHARS`].
fn plain(text: &str) -> String {
    let text: String = text.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '\\')).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > MAX_TITLE_CHARS {
        text.chars().take(MAX_TITLE_CHARS).collect::<String>().trim_end().to_string() + "…"
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(title: Option<&str>, markdown: &str) -> Chapter {
        Chapter { title: title.map(String::from), markdown: markdown.into() }
    }

    fn long(start: &str) -> String {
        format!("{start}\n\n{}", "Call me Ishmael, some years ago. ".repeat(20))
    }

    fn notes(rel: &str, book: Book) -> Vec<(String, String, String)> {
        entries(Path::new(rel), "epub", Route::Epub, &[rel.to_string()], book, 0, &[])
            .into_iter()
            .map(|e| {
                let p = e.result.unwrap();
                (p.folder, p.title, p.body)
            })
            .collect()
    }

    #[test]
    fn chapters_become_numbered_notes_in_a_folder_named_after_the_file() {
        let book = Book {
            title: Some("Moby-Dick; or, The Whale".into()),
            fields: vec![("book", "Moby-Dick; or, The Whale".into()), ("author", "Herman Melville".into())],
            chapters: vec![
                chapter(Some("Cover"), ""),
                chapter(Some("Title page"), "**Moby-Dick**\n\nHerman Melville"),
                chapter(Some("Loomings"), &long("# CHAPTER 1\n\nSee [the chapel](chapter:3) and [the cover](chapter:0). Note [[1]](chapter:3), [see\nbelow](chapter:3).")),
                chapter(None, &long("## The *Chapel*\n\nBack to [Loomings](chapter:2), or [here](chapter:3).")),
                chapter(None, "Printed in Nantucket."),
            ],
            warnings: vec!["a warning about the book".into()],
        };
        let notes = notes("books/moby dick.epub", book);
        let titles: Vec<(&str, &str)> = notes.iter().map(|(folder, title, _)| (folder.as_str(), title.as_str())).collect();
        assert_eq!(titles, [("books/moby dick", "01 Loomings"), ("books/moby dick", "02 The Chapel")]);
        let (first, second) = (&notes[0].2, &notes[1].2);
        assert!(first.contains(r#"book: "Moby-Dick; or, The Whale""#) && first.contains("author: Herman Melville"), "{first}");
        assert!(second.contains("author: Herman Melville"));
        // The title page is in front of the first chapter, the colophon after the last.
        assert!(first.find("Herman Melville\n\n# CHAPTER 1").is_some(), "{first}");
        assert!(second.trim_end().ends_with("Printed in Nantucket."));
        // Links: to another note a wikilink, to this note or to nothing the words.
        assert!(first.contains("See [[moby dick/02 The Chapel|the chapel]] and the cover."), "{first}");
        assert!(first.contains("Note [[moby dick/02 The Chapel|(1)]], [[moby dick/02 The Chapel|see below]]."), "{first}");
        assert!(second.contains("Back to [[moby dick/01 Loomings|Loomings]], or here."), "{second}");
    }

    #[test]
    fn a_file_name_that_says_nothing_gives_way_to_the_books_title() {
        let book = |title: Option<&str>| Book {
            title: title.map(String::from),
            chapters: vec![chapter(None, &long("No heading here.")), chapter(None, &long("Nor here."))],
            ..Default::default()
        };
        let named = notes("books/12345.epub", book(Some("Moby-Dick: The Whale")));
        assert_eq!((named[0].0.as_str(), named[0].1.as_str()), ("books/Moby-Dick - The Whale", "01 Moby-Dick: The Whale"));
        assert_eq!(named.len(), 2);
        let unnamed = notes("books/12345.epub", book(None));
        assert_eq!((unnamed[0].0.as_str(), unnamed[0].1.as_str()), ("books/12345", "01 12345"));
        // A book of one chapter is one note, with the same rule for its name.
        let one = |title: Option<&str>| {
            let mut book = book(title);
            book.chapters.truncate(1);
            book.chapters[0].markdown += " See [above](chapter:0).";
            notes("books/12345.epub", book)
        };
        let named = one(Some("Moby-Dick: The Whale"));
        assert_eq!((named[0].0.as_str(), named[0].1.as_str()), ("books", "Moby-Dick: The Whale"));
        assert!(named[0].2.trim_end().ends_with("See above."), "{}", named[0].2);
        assert_eq!(one(None)[0].1, "12345");
    }

    #[test]
    fn a_book_of_short_pieces_is_one_note_and_an_empty_one_is_skipped() {
        let short = Book { chapters: vec![chapter(Some("One"), "A line."), chapter(Some("Two"), "Another.")], ..Default::default() };
        let notes = notes("verse/poems.epub", short);
        assert_eq!(notes.len(), 1);
        assert_eq!((notes[0].0.as_str(), notes[0].1.as_str()), ("verse", "poems"), "a note, not a folder");
        assert!(notes[0].2.contains("A line.\n\nAnother."));
        let empty = Book { chapters: vec![chapter(Some("Cover"), "  \n")], ..Default::default() };
        let entries = entries(Path::new("empty.epub"), "epub", Route::Epub, &["empty.epub".to_string()], empty, 0, &[]);
        assert_eq!(entries[0].result.as_ref().unwrap_err().to_string(), "no text in the book");
    }

    #[test]
    fn many_chapters_get_numbers_of_the_same_width() {
        let chapters = (0..120).map(|i| chapter(Some(&format!("Part {i}")), &long("Text."))).collect();
        let notes = notes("long.epub", Book { chapters, ..Default::default() });
        assert_eq!((notes[0].1.as_str(), notes[119].1.as_str()), ("001 Part 0", "120 Part 119"));
    }

    #[test]
    fn names_that_would_break_a_link_are_changed() {
        let chapters = vec![chapter(Some("README.md"), &long("To [two](chapter:1).")), chapter(Some("Two"), &long("Text."))];
        let notes = notes("books/C# [2nd] | notes.epub", Book { chapters, ..Default::default() });
        assert_eq!((notes[0].0.as_str(), notes[0].1.as_str()), ("books/C (2nd) - notes", "01 README md"));
        assert!(notes[0].2.contains("To [[C (2nd) - notes/02 Two|two]]."), "{}", notes[0].2);
    }

    #[test]
    fn rules_and_dates_work_on_chapters_and_the_book_names_its_author() {
        use crate::import::rules::{Rule, Source as From, Target};
        let rule = |source, pattern: &str, target| {
            Rule { name: "r".into(), enabled: true, source, lines: 3, pattern: pattern.into(), target, map: vec![], strip: false }
                .compile()
                .unwrap()
        };
        let rules = [rule(From::Body, r"(whale)", Target::Tag), rule(From::Body, r"by (\w+)", Target::Author)];
        let book = Book {
            fields: vec![("author", "Herman Melville".into())],
            chapters: vec![chapter(Some("Log 2019-03-04"), &long("A whale, told by Ishmael.")), chapter(Some("Two"), &long("Text."))],
            ..Default::default()
        };
        let entries = entries(Path::new("moby.epub"), "epub", Route::Epub, &["moby.epub".to_string()], book, 1_700_000_000_000, &rules);
        let first = entries[0].result.as_ref().unwrap();
        assert!(first.body.contains("whale") && first.body.contains("tags:"), "the rule's tag: {}", first.body);
        assert!(first.body.contains("author: Herman Melville") && !first.body.contains("author: Ishmael"), "{}", first.body);
        assert_eq!(first.created_at, chrono::DateTime::parse_from_rfc3339("2019-03-04T00:00:00Z").unwrap().timestamp_millis());
        assert_eq!(entries[1].result.as_ref().unwrap().created_at, 1_700_000_000_000, "the book file's time");
    }
}
