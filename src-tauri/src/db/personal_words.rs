//! The user's own words for the spell checker (#320), which count as right. Vault data:
//! they are kept in the vault's encrypted `settings` table and nowhere else. The frontend
//! reads them once after unlock and judges words with its copy, so a check needs no vault.

use super::{Result, Vault};

/// JSON `["<word>", …]`, sorted. No key means no words.
pub const PERSONAL_WORDS_SETTING: &str = "personal_words";

impl Vault {
    /// The words, sorted. A stored value this version can't read counts as none, so a
    /// vault another version wrote to still opens.
    pub fn personal_words(&self) -> Result<Vec<String>> {
        Ok(self
            .setting(PERSONAL_WORDS_SETTING)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default())
    }

    /// Adds a word, and returns them all. A word that is there already, or is empty,
    /// changes nothing.
    pub fn add_personal_word(&self, word: &str) -> Result<Vec<String>> {
        let mut words = self.personal_words()?;
        let word = word.trim();
        if !word.is_empty() && !words.iter().any(|w| w == word) {
            words.push(word.to_owned());
            words.sort_by_cached_key(|w| (w.to_lowercase(), w.clone()));
            self.store_personal_words(&words)?;
        }
        Ok(words)
    }

    /// Removes a word, and returns the ones left.
    pub fn remove_personal_word(&self, word: &str) -> Result<Vec<String>> {
        let mut words = self.personal_words()?;
        let before = words.len();
        words.retain(|w| w != word);
        if words.is_empty() && before > 0 {
            self.delete_setting(PERSONAL_WORDS_SETTING)?;
        } else if words.len() < before {
            self.store_personal_words(&words)?;
        }
        Ok(words)
    }

    fn store_personal_words(&self, words: &[String]) -> Result<()> {
        self.set_setting(PERSONAL_WORDS_SETTING, &serde_json::to_string(words).expect("words serialise"))
    }
}
