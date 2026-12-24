//! Spell checking (#318). The words are note content: they go to the checker in memory
//! and nowhere else. Neither command uses the vault, so a check never delays opening or
//! saving a note; both run off the main thread, as suggestions can take a second.

use serde::Serialize;
use tauri::State;

use super::Result;
use crate::spelling::{LANGUAGES, Spelling};

/// A language to choose in Settings.
#[derive(Debug, Serialize)]
pub struct SpellLanguage {
    pub id: &'static str,
    pub name: &'static str,
}

/// The languages the checker has a dictionary for.
#[tauri::command]
pub fn spell_languages() -> Vec<SpellLanguage> {
    LANGUAGES.iter().map(|l| SpellLanguage { id: l.id, name: l.name }).collect()
}

/// The `words` that are wrong in every one of `languages`, as they were sent.
#[tauri::command(async)]
pub fn check_words(spelling: State<'_, Spelling>, words: Vec<String>, languages: Vec<String>) -> Result<Vec<String>> {
    Ok(spelling.misspelled(words, &languages)?)
}

/// Corrections for one wrong word, the closest first.
#[tauri::command(async)]
pub fn suggest_words(spelling: State<'_, Spelling>, word: String, languages: Vec<String>) -> Result<Vec<String>> {
    Ok(spelling.suggestions(&word, &languages)?)
}
