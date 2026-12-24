mod common;

use hush_lib::db::{PERSONAL_WORDS_SETTING, Vault};

#[test]
fn words_are_kept_in_the_settings_table_and_survive_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.hush");
    let vault = Vault::create(&path, common::PASS).unwrap();
    assert!(vault.personal_words().unwrap().is_empty());
    vault.add_personal_word("zeilbootverhuurbedrijf").unwrap();
    vault.add_personal_word("Wantij").unwrap();
    let words = vault.add_personal_word(" havenmeesterkantoor ").unwrap();
    assert_eq!(words, ["havenmeesterkantoor", "Wantij", "zeilbootverhuurbedrijf"]);
    vault.close().unwrap();

    let vault = Vault::open(&path, common::PASS).unwrap();
    assert_eq!(vault.personal_words().unwrap(), words);
    assert!(vault.setting(PERSONAL_WORDS_SETTING).unwrap().is_some());
}

#[test]
fn a_word_is_added_once_and_an_empty_one_not_at_all() {
    let (_dir, vault) = common::vault();
    vault.add_personal_word("Wantij").unwrap();
    vault.add_personal_word("Wantij").unwrap();
    assert_eq!(vault.add_personal_word("  ").unwrap(), ["Wantij"]);
}

#[test]
fn removing_the_last_word_removes_the_key() {
    let (_dir, vault) = common::vault();
    vault.add_personal_word("een").unwrap();
    vault.add_personal_word("twee").unwrap();
    assert_eq!(vault.remove_personal_word("een").unwrap(), ["twee"]);
    assert_eq!(vault.remove_personal_word("drie").unwrap(), ["twee"], "not there: nothing changes");
    assert!(vault.remove_personal_word("twee").unwrap().is_empty());
    assert_eq!(vault.setting(PERSONAL_WORDS_SETTING).unwrap(), None);
}

#[test]
fn another_vault_does_not_have_them() {
    let ((_a, one), (_b, other)) = (common::vault(), common::vault());
    one.add_personal_word("Wantij").unwrap();
    assert!(other.personal_words().unwrap().is_empty());
}

#[test]
fn a_value_this_version_cannot_read_counts_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.hush");
    let vault = Vault::create(&path, common::PASS).unwrap();
    vault.set_setting(PERSONAL_WORDS_SETTING, r#"{"nl":["Wantij"]}"#).unwrap();
    vault.close().unwrap();
    let vault = Vault::open(&path, common::PASS).unwrap();
    assert!(vault.personal_words().unwrap().is_empty());
    assert_eq!(vault.add_personal_word("Wantij").unwrap(), ["Wantij"]);
}
