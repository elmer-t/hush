//! The offline spell checker (#318): Hunspell dictionaries, read by the `spellbook`
//! crate (see `docs/decisions.md`, Spell checking). No network code, and no vault: the
//! words it is asked about are note content, so they are never logged, stored or put in
//! an error message.
//!
//! Everything language-specific is a [`Language`] and its files in the `dictionaries`
//! resource folder: another language is another entry in [`LANGUAGES`].

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use spellbook::Dictionary;

/// A dictionary file and its pinned checksum.
#[derive(Debug, Clone, Copy)]
pub struct DictionaryFile {
    pub name: &'static str,
    pub sha256: &'static str,
}

/// A language the checker knows.
#[derive(Debug, Clone, Copy)]
pub struct Language {
    /// BCP 47, as the frontend names it.
    pub id: &'static str,
    pub name: &'static str,
    pub licence: &'static str,
    /// The affix rules.
    pub aff: DictionaryFile,
    /// The words.
    pub dic: DictionaryFile,
}

/// Every language Hush can check, in the order Settings shows them. All ship with the app.
pub const LANGUAGES: &[Language] = &[
    // OpenTaal, from the npm package dictionary-nl 2.0.0.
    Language {
        id: "nl",
        name: "Dutch",
        licence: "BSD-3-Clause OR CC-BY-3.0",
        aff: DictionaryFile {
            name: "nl.aff",
            sha256: "b430d9cf5f4170d9e5072397927e1402b34aa877d1f4c8fbc00dab6370d87312",
        },
        dic: DictionaryFile {
            name: "nl.dic",
            sha256: "be192fdc36efd39dde0fb9a5a113143e0a906782e81ed68a74a710edced378d0",
        },
    },
    // SCOWL's en_US, from the npm package dictionary-en 4.0.0.
    Language {
        id: "en-US",
        name: "English (US)",
        licence: "MIT AND BSD",
        aff: DictionaryFile {
            name: "en-US.aff",
            sha256: "8ae1f19d4840d957728ad90555d5a8dff6cc5c046279c95ff0c00fc0a0136c7b",
        },
        dic: DictionaryFile {
            name: "en-US.dic",
            sha256: "f0b1a234bd178bdd01875b2a392a9647f888b8fe879f79c52aae62c2759b3647",
        },
    },
];

/// Longer words are not looked up: they are no words (a key, a run of letters), and
/// suggestions take longer with every letter. They count as right.
const MAX_WORD_CHARS: usize = 64;
const MAX_SUGGESTIONS: usize = 5;

#[derive(Debug, Clone, thiserror::Error)]
pub enum SpellingError {
    #[error("this version of Hush has no dictionary for “{0}”")]
    UnknownLanguage(String),
    #[error("dictionary file {0} is missing")]
    Missing(&'static str),
    #[error("dictionary file {0} failed its checksum")]
    Checksum(&'static str),
    #[error("could not read dictionary file {file}: {message}")]
    Unreadable { file: &'static str, message: String },
    #[error("could not use the {0} dictionary")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, SpellingError>;

type Loaded = Result<Arc<Dictionary>>;

/// The dictionaries, each loaded the first time a word is checked in its language and
/// kept until the app closes. A failure is kept too, so a damaged file isn't read again
/// for every check.
pub struct Spelling {
    dir: PathBuf,
    loaded: Mutex<HashMap<&'static str, Loaded>>,
}

impl Spelling {
    /// `dir` holds the files of [`LANGUAGES`]. Nothing is read yet.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, loaded: Mutex::default() }
    }

    /// The `words` that none of `languages` accepts, as they were given. With no language
    /// there is nothing to check against, so nothing is wrong. An error when one of the
    /// dictionaries can't be used: without it, every word of its language would be wrong.
    pub fn misspelled(&self, words: Vec<String>, languages: &[String]) -> Result<Vec<String>> {
        let dictionaries = self.dictionaries(languages)?;
        if dictionaries.is_empty() {
            return Ok(Vec::new());
        }
        Ok(words
            .into_iter()
            .filter(|word| !too_long(word) && !dictionaries.iter().any(|d| d.check(word)))
            .collect())
    }

    /// Corrections for `word` from all of `languages`, the closest first.
    pub fn suggestions(&self, word: &str, languages: &[String]) -> Result<Vec<String>> {
        if too_long(word) {
            return Ok(Vec::new());
        }
        let mut all: Vec<String> = Vec::new();
        for dictionary in self.dictionaries(languages)? {
            let mut found = Vec::new();
            dictionary.suggest(word, &mut found);
            for suggestion in found {
                if !all.contains(&suggestion) {
                    all.push(suggestion);
                }
            }
        }
        // Each dictionary's own order is kept between equals: the sort is stable.
        all.sort_by_cached_key(|suggestion| distance(word, suggestion));
        all.truncate(MAX_SUGGESTIONS);
        Ok(all)
    }

    fn dictionaries(&self, languages: &[String]) -> Result<Vec<Arc<Dictionary>>> {
        languages.iter().map(|id| self.dictionary(id)).collect()
    }

    fn dictionary(&self, id: &str) -> Loaded {
        let language =
            LANGUAGES.iter().find(|l| l.id == id).ok_or_else(|| SpellingError::UnknownLanguage(id.to_owned()))?;
        // Held while a dictionary loads (under 0.1 s), so two checks at once load it once.
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        loaded.entry(language.id).or_insert_with(|| self.load(language)).clone()
    }

    fn load(&self, language: &Language) -> Loaded {
        let (aff, dic) = (self.read(language.aff)?, self.read(language.dic)?);
        Dictionary::new(&aff, &dic).map(Arc::new).map_err(|_| SpellingError::Invalid(language.name))
    }

    fn read(&self, file: DictionaryFile) -> Result<String> {
        let unreadable = |message: String| SpellingError::Unreadable { file: file.name, message };
        let bytes = fs::read(self.dir.join(file.name)).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => SpellingError::Missing(file.name),
            _ => unreadable(e.to_string()),
        })?;
        let sum: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if sum != file.sha256 {
            return Err(SpellingError::Checksum(file.name));
        }
        String::from_utf8(bytes).map_err(|e| unreadable(e.to_string()))
    }
}

fn too_long(word: &str) -> bool {
    word.chars().nth(MAX_WORD_CHARS).is_some()
}

/// How many letters to add, remove, replace or swap with the next to get from `a` to `b`,
/// ignoring case.
fn distance(a: &str, b: &str) -> usize {
    let [a, b] = [a, b].map(|s| s.to_lowercase().chars().collect::<Vec<char>>());
    // Row `i`: from the first `i` letters of `a` to every start of `b`.
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let replace = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut least = replace.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                least = least.min(rows[i - 2][j - 2] + 1);
            }
            row.push(least);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn bundled() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("dictionaries")
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    fn wrong(spelling: &Spelling, words: &[&str], languages: &[&str]) -> Vec<String> {
        spelling.misspelled(strings(words), &strings(languages)).unwrap()
    }

    /// The bundled dictionaries, copied so a test can damage them.
    fn copied() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for language in LANGUAGES {
            for file in [language.aff, language.dic] {
                fs::copy(bundled().join(file.name), dir.path().join(file.name)).unwrap();
            }
        }
        dir
    }

    #[test]
    fn a_word_is_right_when_one_language_accepts_it() {
        let spelling = Spelling::new(bundled());
        let words = ["zeilboot", "weather", "recieve", "onmiddellijk", "onmidellijk", "verassing", "Received"];
        assert_eq!(wrong(&spelling, &words, &["nl", "en-US"]), ["recieve", "onmidellijk", "verassing"]);
        assert_eq!(wrong(&spelling, &["zeilboot", "weather"], &["nl"]), ["weather"]);
        assert_eq!(wrong(&spelling, &["zeilboot", "weather"], &["en-US"]), ["zeilboot"]);
        assert!(wrong(&spelling, &["recieve"], &[]).is_empty(), "no language, nothing to check against");
    }

    /// Forms the editor sends whole: a full stop, a hyphen or an apostrophe is part of them.
    #[test]
    fn punctuation_inside_a_word_counts() {
        let spelling = Spelling::new(bundled());
        let words = ["enz.", "enz", "zee-egel", "auto's", "auto’s", "foto's", "'s", "'s-Gravenhage", "don't", "don’t"];
        assert_eq!(wrong(&spelling, &words, &["nl", "en-US"]), ["enz"]);
    }

    /// What the dictionary and its compound rules make of five correct compounds. The last
    /// two are a known limit (docs/decisions.md); a change here is worth knowing about.
    #[test]
    fn dutch_compounds() {
        let spelling = Spelling::new(bundled());
        let words = [
            "pensioenberekening",
            "softwareontwikkelaar",
            "arbeidsongeschiktheidsverzekering",
            "havenmeesterkantoor",
            "zeilbootverhuurbedrijf",
        ];
        assert_eq!(wrong(&spelling, &words, &["nl"]), ["havenmeesterkantoor", "zeilbootverhuurbedrijf"]);
    }

    #[test]
    fn suggests_the_closest_words_of_both_languages() {
        let spelling = Spelling::new(bundled());
        let both = strings(&["nl", "en-US"]);
        for (word, right) in [("recieve", "receive"), ("onmidellijk", "onmiddellijk"), ("verassing", "verrassing")] {
            let found = spelling.suggestions(word, &both).unwrap();
            assert_eq!(found.first().map(String::as_str), Some(right), "{found:?}");
            assert!(found.len() <= MAX_SUGGESTIONS);
            let mut unique = found.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), found.len(), "{found:?}");
        }
    }

    /// Release builds abort on a panic, so nothing a note can hold may cause one.
    #[test]
    fn garbage_does_not_panic() {
        let spelling = Spelling::new(bundled());
        let both = strings(&["nl", "en-US"]);
        let garbage = [
            String::new(),
            "a".repeat(100_000),
            "a".repeat(MAX_WORD_CHARS),
            "é".repeat(MAX_WORD_CHARS + 1),
            "...".into(),
            "-".into(),
            "--'’.".into(),
            "🙂".into(),
            "👩‍👩‍👧".into(),
            "a\u{301}\u{301}\u{301}".into(),
            "\u{301}".into(),
            "\0\u{1}\u{7f}".into(),
            "\u{202e}abc".into(),
            "İıſß".into(),
            "日本語".into(),
            "a b\nc".into(),
            "12/34".into(),
        ];
        for word in garbage {
            spelling.misspelled(vec![word.clone()], &both).unwrap();
            spelling.suggestions(&word, &both).unwrap();
        }
        assert!(wrong(&spelling, &[&"x".repeat(MAX_WORD_CHARS + 1)], &["nl"]).is_empty(), "too long to be a word");
    }

    /// The crate cuts words at byte positions: mixes letters of one to four bytes.
    #[test]
    fn random_words_do_not_panic() {
        const LETTERS: [char; 16] =
            ['a', 'e', 'k', 's', 'I', 'Z', '\'', '-', '.', '1', 'é', 'ĳ', 'ß', '\u{301}', '語', '🙂'];
        let spelling = Spelling::new(bundled());
        let both = strings(&["nl", "en-US"]);
        let mut seed = 42u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % below
        };
        for round in 0..2_000 {
            let length = 1 + random(12);
            let word: String = (0..length).map(|_| LETTERS[random(LETTERS.len())]).collect();
            spelling.misspelled(vec![word.clone()], &both).unwrap();
            // Suggestions are slow in a debug build.
            if round % 200 == 0 {
                spelling.suggestions(&word, &both).unwrap();
            }
        }
    }

    #[test]
    fn a_missing_or_damaged_dictionary_is_an_error_for_its_language_only() {
        let dir = copied();
        fs::remove_file(dir.path().join("nl.dic")).unwrap();
        fs::write(dir.path().join("en-US.aff"), "SET UTF-8\n").unwrap();
        let spelling = Spelling::new(dir.path().to_owned());
        let error = |id: &str| spelling.misspelled(strings(&["secretword"]), &strings(&[id])).unwrap_err().to_string();
        assert_eq!(error("nl"), "dictionary file nl.dic is missing");
        assert_eq!(error("en-US"), "dictionary file en-US.aff failed its checksum");
        assert_eq!(error("xx"), "this version of Hush has no dictionary for “xx”");

        let dir = copied();
        fs::remove_file(dir.path().join("nl.dic")).unwrap();
        let spelling = Spelling::new(dir.path().to_owned());
        assert_eq!(wrong(&spelling, &["recieve"], &["en-US"]), ["recieve"], "the other language still works");
        let both = strings(&["nl", "en-US"]);
        assert!(spelling.misspelled(strings(&["zeilboot"]), &both).is_err(), "not every Dutch word is wrong");
    }

    #[test]
    fn distance_counts_letters() {
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("Recieve", "receive"), 1, "a swap is one step");
        assert_eq!(distance("verassing", "verrassing"), 1);
        assert_eq!(distance("één", "een"), 2);
    }
}
