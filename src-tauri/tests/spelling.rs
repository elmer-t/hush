//! Spell checking benchmark on the bundled dictionaries. Ignored, so it only runs on request:
//!
//! ```text
//! cargo test --release --manifest-path src-tauri/Cargo.toml --test spelling -- --ignored --nocapture
//! ```

use std::path::Path;
use std::time::Instant;

use hush_lib::spelling::{LANGUAGES, Spelling};

const TEXT: &str = "de snelle bruine vos schrijft een notitie over zeilen en ontvangt verschillende berichten \
    voor het ontbijt omdat het weer slecht was the quick brown fox writes a private note about sailing and \
    receives several encrypted messages before breakfast";
const COMPOUNDS: &str = "arbeidsongeschiktheidsverzekering pensioenberekening havenmeesterkantoor zeilbootverhuurbedrijf";
const ROUNDS: usize = 500;

fn strings(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
#[ignore = "benchmark"]
fn speed() {
    let spelling = Spelling::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("dictionaries"));
    let all: Vec<String> = LANGUAGES.iter().map(|l| l.id.to_owned()).collect();
    for id in &all {
        let start = Instant::now();
        spelling.misspelled(vec!["a".into()], std::slice::from_ref(id)).unwrap();
        println!("load {id}: {:.1?}", start.elapsed());
    }
    for (name, text) in [("running text", TEXT), ("Dutch compounds", COMPOUNDS)] {
        let words: Vec<String> = strings(text).into_iter().cycle().take(strings(text).len() * ROUNDS).collect();
        let count = words.len();
        let start = Instant::now();
        spelling.misspelled(words, &all).unwrap();
        println!("check {name}: {:.2} µs per word", start.elapsed().as_secs_f64() * 1e6 / count as f64);
    }
    for word in ["recieve", "onmidellijk", "verassing", "zeilbootverhuurbedrjif"] {
        let start = Instant::now();
        let found = spelling.suggestions(word, &all).unwrap();
        println!("suggest {word}: {:.0?} {found:?}", start.elapsed());
    }
}
