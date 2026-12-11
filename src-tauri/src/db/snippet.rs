//! The snippet of a search hit, cut from the note's body here instead of by FTS5's
//! `snippet()`.
//!
//! `snippet()` runs the query again for the note: for a query ending in a word start
//! that merges the lists of every word with that start once more (most of what such a
//! search costs on a large vault), and its work grows faster than the number of matches
//! in the note, so a page of long notes full of a common word took seconds. Reading the
//! body and finding the words in it costs microseconds a note.
//!
//! The words are split and folded as the index's tokenizer does it (`unicode61
//! remove_diacritics 2`) for ASCII and for accented Latin letters. Text with other
//! letters may fold differently there; [`Snippet::Unsure`] says so when nothing was
//! found, and the caller asks FTS5 for that note.

use super::{HIGHLIGHT_END, HIGHLIGHT_START};

/// Tokens in a snippet, as `snippet()` was asked for.
const WINDOW: usize = 16;
/// Tokens shown before the first match in the window.
const LEAD: usize = 5;
/// Windows are tried at this many matches at most; a note can hold thousands.
const MAX_ANCHORS: usize = 200;

/// What a search's words look for in a body: each needle is a word or a phrase (its
/// tokens in a row), and the last token of the last needle may be a word start.
#[derive(Debug, PartialEq)]
pub(super) struct Needles {
    phrases: Vec<Vec<String>>,
    prefix: bool,
    /// A needle holds a letter this module can't be sure to fold as the index does.
    unsure: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum Snippet {
    Found(String),
    /// The body has no match.
    None,
    /// No match was found, but the body or the needles hold letters that the index may
    /// fold differently: only FTS5 can tell.
    Unsure,
}

impl Needles {
    /// The needles of an FTS5 query as `fts_query` and `phrase_query` write it: quoted
    /// strings, all of which must match, the last one with `*` when it is a word start.
    pub(super) fn of_fts_query(query: &str) -> Self {
        let mut phrases = Vec::new();
        let mut unsure = false;
        let mut parts = query.split('"');
        // Outside the quotes, inside, outside, ...
        parts.next();
        while let (Some(inside), outside) = (parts.next(), parts.next()) {
            let mut tokens = Vec::new();
            for_each_token(inside, &mut unsure, |token, _, _| {
                tokens.push(token.to_string());
                true
            });
            if !tokens.is_empty() {
                phrases.push(tokens);
            }
            if outside.is_none() {
                break;
            }
        }
        Self { phrases, prefix: query.trim_end().ends_with('*'), unsure }
    }

    /// Whether the needle `n` ends at the newest token of `recent` (oldest first).
    fn ends_at(&self, n: usize, recent: &[String]) -> bool {
        let needle = &self.phrases[n];
        if needle.len() > recent.len() {
            return false;
        }
        let tail = &recent[recent.len() - needle.len()..];
        let last = needle.len() - 1;
        let prefix = self.prefix && n == self.phrases.len() - 1;
        needle.iter().zip(tail).enumerate().all(|(i, (want, have))| {
            if i == last && prefix { have.starts_with(want.as_str()) } else { have == want }
        })
    }
}

/// A match: tokens `first..=last` of the body are needle `needle`.
struct Match {
    first: usize,
    last: usize,
    needle: usize,
}

/// The part of `body` around its matches of `needles`: [`WINDOW`] tokens with the most
/// different needles in them (the first such part), the matches between
/// [`HIGHLIGHT_START`] and [`HIGHLIGHT_END`], and `…` where the body goes on.
pub(super) fn snippet(body: &str, needles: &Needles) -> Snippet {
    if needles.phrases.is_empty() {
        return Snippet::None;
    }
    let longest = needles.phrases.iter().map(Vec::len).max().unwrap_or(1);
    let mut unsure = needles.unsure;
    // Byte ranges of every token, and the folded text of the last `longest` of them.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut recent: Vec<String> = Vec::with_capacity(longest + 1);
    let mut matches: Vec<Match> = Vec::new();
    // Set once a window holds every needle: the tokens the scan still needs, which is
    // that window and one token more (to know whether the body goes on).
    let mut enough: Option<usize> = None;
    for_each_token(body, &mut unsure, |token, start, end| {
        let at = spans.len();
        spans.push((start, end));
        if recent.len() == longest {
            recent.rotate_left(1);
            let slot = recent.last_mut().expect("longest is at least 1");
            slot.clear();
            slot.push_str(token);
        } else {
            recent.push(token.to_string());
        }
        let before = matches.len();
        for n in 0..needles.phrases.len() {
            if needles.ends_at(n, &recent) {
                matches.push(Match { first: at + 1 - needles.phrases[n].len(), last: at, needle: n });
            }
        }
        if let Some(enough) = enough {
            return spans.len() < enough;
        }
        if matches.len() > before {
            // Only a window that holds the newest match can have become complete.
            let full = matches.iter().rev().take_while(|a| a.first + WINDOW > at).any(|a| {
                let from = a.first.saturating_sub(LEAD);
                needles_in(&matches, from, from + WINDOW, needles.phrases.len()) == needles.phrases.len()
            });
            if full {
                enough = Some(at + WINDOW + 2);
            }
        }
        true
    });
    if matches.is_empty() {
        return if unsure { Snippet::Unsure } else { Snippet::None };
    }

    // The window with the most different needles, the first one on a tie.
    let mut best = (0usize, 0usize);
    for anchor in matches.iter().take(MAX_ANCHORS) {
        let start = window_start(anchor.first, spans.len());
        let score = needles_in(&matches, start, start + WINDOW, needles.phrases.len());
        if score > best.1 {
            best = (start, score);
            if score == needles.phrases.len() {
                break;
            }
        }
    }
    let start = best.0;
    let end = (start + WINDOW).min(spans.len());

    // Which tokens of the window are highlighted; a phrase is one highlight.
    let mut marked = vec![false; end - start];
    let mut joined = vec![false; end - start];
    for m in matches.iter().filter(|m| m.first >= start && m.last < end) {
        for t in m.first..=m.last {
            marked[t - start] = true;
            if t > m.first {
                joined[t - start] = true;
            }
        }
    }
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    let mut open = false;
    for t in start..end {
        let (from, to) = spans[t];
        let i = t - start;
        if t > start {
            let between = &body[spans[t - 1].1..from];
            if open && !(marked[i] && joined[i]) {
                out.push(HIGHLIGHT_END);
                open = false;
            }
            out.push_str(between);
        }
        if marked[i] && !open {
            out.push(HIGHLIGHT_START);
            open = true;
        }
        out.push_str(&body[from..to]);
        if open && !marked.get(i + 1).copied().unwrap_or(false) {
            out.push(HIGHLIGHT_END);
            open = false;
        }
    }
    if open {
        out.push(HIGHLIGHT_END);
    }
    if end < spans.len() {
        out.push('…');
    } else {
        // What follows the last token (a full stop, say) belongs to the text.
        out.push_str(body[spans[end - 1].1..].trim_end());
    }
    Snippet::Found(out)
}

/// How many of the `needles` needles have a match within tokens `from..to`.
fn needles_in(matches: &[Match], from: usize, to: usize, needles: usize) -> usize {
    let mut seen = vec![false; needles];
    for m in matches.iter().filter(|m| m.first >= from && m.last < to) {
        seen[m.needle] = true;
    }
    seen.iter().filter(|s| **s).count()
}

/// Where the window showing the match at token `first` starts, in a body of `tokens`.
fn window_start(first: usize, tokens: usize) -> usize {
    first.saturating_sub(LEAD).min(tokens.saturating_sub(WINDOW))
}

/// Calls `f` with each token of `text`, folded (lower case, without diacritics), and
/// its byte range, until `f` returns false. Sets `unsure` when a letter may fold differently in the index.
fn for_each_token(text: &str, unsure: &mut bool, mut f: impl FnMut(&str, usize, usize) -> bool) {
    let mut token = String::new();
    let mut start = 0;
    for (at, c) in text.char_indices() {
        let folded = if c.is_ascii() {
            c.is_ascii_alphanumeric().then(|| c.to_ascii_lowercase())
        } else if is_combining_mark(c) {
            // A diacritic of the letter before it: part of the token, and removed.
            if !token.is_empty() {
                continue;
            }
            None
        } else if c.is_alphanumeric() {
            let lower = c.to_lowercase().next().unwrap_or(c);
            Some(without_diacritic(lower).unwrap_or_else(|| {
                *unsure = true;
                lower
            }))
        } else {
            None
        };
        match folded {
            Some(c) => {
                if token.is_empty() {
                    start = at;
                }
                token.push(c);
            }
            None => {
                if !token.is_empty() {
                    if !f(&token, start, at) {
                        return;
                    }
                    token.clear();
                }
            }
        }
    }
    if !token.is_empty() {
        f(&token, start, text.len());
    }
}

fn is_combining_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// The base letter of a lower-case accented Latin letter (Latin-1 Supplement and Latin
/// Extended-A); `None` for any other letter.
fn without_diacritic(c: char) -> Option<char> {
    Some(match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Needles, Snippet, snippet};

    fn found(body: &str, query: &str) -> String {
        match snippet(body, &Needles::of_fts_query(query)) {
            Snippet::Found(s) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn needles_come_from_the_fts_query() {
        let n = Needles::of_fts_query(r#""old" "9 years" "ago"*"#);
        assert_eq!(n.phrases, [vec!["old"], vec!["9", "years"], vec!["ago"]]);
        assert!(n.prefix && !n.unsure);
        let n = Needles::of_fts_query(r#""Foo-Bar""#);
        assert_eq!(n.phrases, [vec!["foo", "bar"]], "split and folded as the tokenizer does");
        assert!(!n.prefix);
        assert!(Needles::of_fts_query(r#""-""#).phrases.is_empty());
    }

    #[test]
    fn highlights_words_word_starts_and_phrases() {
        assert_eq!(found("A tall Lighthouse, by the sea.", r#""lighthouse""#), "A tall \u{2}Lighthouse\u{3}, by the sea.");
        assert_eq!(found("Many lighthouses stand.", r#""light"*"#), "Many \u{2}lighthouses\u{3} stand.");
        assert_eq!(snippet("Many lighthouses stand.", &Needles::of_fts_query(r#""light""#)), Snippet::None, "a whole word only");
        assert_eq!(found("It took 9 years to build.", r#""9 years""#), "It took \u{2}9 years\u{3} to build.");
        assert_eq!(found("It took 9 years to build.", r#""9 yea"*"#), "It took \u{2}9 years\u{3} to build.");
        assert_eq!(found("Years ago, 9 of them.", r#""9" "years""#), "\u{2}Years\u{3} ago, \u{2}9\u{3} of them.");
        assert_eq!(found("9 years, 9 years", r#""9 years""#), "\u{2}9 years\u{3}, \u{2}9 years\u{3}");
        // Only the last needle is a word start.
        assert_eq!(found("light lighthouse", r#""light" "light"*"#), "\u{2}light\u{3} \u{2}lighthouse\u{3}");
    }

    #[test]
    fn folds_case_and_diacritics_like_the_index() {
        assert_eq!(found("Een CAFÉ in Zürich", r#""cafe""#), "Een \u{2}CAFÉ\u{3} in Zürich");
        assert_eq!(found("Een cafe", r#""café""#), "Een \u{2}cafe\u{3}");
        assert_eq!(found("cafe\u{301} open", r#""cafe""#), "\u{2}cafe\u{301}\u{3} open", "a combining accent");
        assert_eq!(found("snake_case and foo.bar", r#""case" "bar""#), "snake_\u{2}case\u{3} and foo.\u{2}bar\u{3}");
    }

    #[test]
    fn unsure_only_when_nothing_is_found_among_other_letters() {
        assert_eq!(snippet("plain text", &Needles::of_fts_query(r#""missing""#)), Snippet::None);
        assert_eq!(snippet("Straße und Ærø", &Needles::of_fts_query(r#""missing""#)), Snippet::Unsure);
        assert_eq!(snippet("Привет мир", &Needles::of_fts_query(r#""мир""#)), Snippet::Found("Привет \u{2}мир\u{3}".into()));
        assert_eq!(snippet("plain text", &Needles::of_fts_query(r#""straße""#)), Snippet::Unsure);
    }

    #[test]
    fn shows_a_window_around_the_match_with_the_most_words() {
        let filler = |n: usize| (0..n).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
        let body = format!("{} alpha {} alpha beta {}", filler(30), filler(30), filler(30));
        let s = found(&body, r#""alpha" "beta""#);
        assert!(s.contains("\u{2}alpha\u{3} \u{2}beta\u{3}"), "{s}");
        assert!(s.starts_with('…') && s.ends_with('…'), "{s}");
        assert_eq!(s.split_whitespace().count(), 16, "{s}");
        // A match at the very end: the window ends with the body.
        let s = found(&format!("{} omega.", filler(40)), r#""omega""#);
        assert!(s.starts_with("…w") && s.ends_with("\u{2}omega\u{3}."), "{s}");
        assert_eq!(s.split_whitespace().count(), 16, "{s}");
    }
}
