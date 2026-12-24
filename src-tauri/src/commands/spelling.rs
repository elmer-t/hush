//! Spell checking (#318). The words are note content: they go to the checker in memory
//! and nowhere else. Checking and suggesting don't use the vault, so they never delay
//! opening or saving a note; both run off the main thread, as suggestions can take a second.
//! The user's own words (#320) are in the vault: the frontend reads them once after unlock.

use serde::Serialize;
use tauri::State;

use super::Result;
use crate::session::Session;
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

/// The open vault's own words, which count as right.
#[tauri::command(async)]
pub fn personal_words(session: State<'_, Session>) -> Result<Vec<String>> {
    Ok(session.with_vault(|v| v.personal_words())?)
}

/// Adds a word to them; returns them all.
#[tauri::command(async)]
pub fn add_personal_word(session: State<'_, Session>, word: String) -> Result<Vec<String>> {
    Ok(session.with_vault(|v| v.add_personal_word(&word))?)
}

/// Removes a word from them; returns the ones left.
#[tauri::command(async)]
pub fn remove_personal_word(session: State<'_, Session>, word: String) -> Result<Vec<String>> {
    Ok(session.with_vault(|v| v.remove_personal_word(&word))?)
}
