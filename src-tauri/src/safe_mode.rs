//! Safe mode (#255): while it is on, the window shows only the code and styles Hush
//! shipped with. It is a per-device flag in `config.json` (on unless the file says
//! otherwise), enforced here in Rust: commands that serve a gated feature call
//! [`Config::require_unsafe`]. The page's content security policy is the strict one of
//! `tauri.conf.json` in both states (#262): nothing here changes it.
//!
//! Gated: custom themes (#256). See docs/decisions.md, Safe mode, for the full lists.

use crate::config::{AppConfig, Config};

/// The start argument that turns safe mode on before the window exists: the way out
/// when a gated feature has made the window unusable.
pub const START_ARGUMENT: &str = "--safe-mode";

/// A gated feature was asked for while safe mode is on.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("safe mode is on; turn it off in Settings → Security to use this")]
pub struct SafeModeOn;

impl AppConfig {
    /// Safe mode is on unless the config says it is off.
    pub fn safe_mode(&self) -> bool {
        !self.safe_mode_off
    }

    /// Turns safe mode on or off. Going on pauses a chosen custom theme (#256): the
    /// choice stays, but turning safe mode off again does not bring the theme back by
    /// itself.
    pub fn set_safe_mode(&mut self, on: bool) {
        self.safe_mode_off = !on;
        if on {
            self.custom_theme_paused = self.custom_theme.is_some();
        }
    }
}

impl Config {
    /// Whether safe mode is on, read from disk now: another instance, or a start with
    /// `--safe-mode`, may have changed it. A missing or unreadable config means on, and
    /// so does a start with `--safe-mode` that could not write the config.
    pub fn safe_mode(&self) -> bool {
        self.safe_mode_forced() || self.get().safe_mode()
    }

    /// For commands that serve a gated feature: refuses while safe mode is on.
    pub fn require_unsafe(&self) -> Result<(), SafeModeOn> {
        if self.safe_mode() { Err(SafeModeOn) } else { Ok(()) }
    }
}

/// Whether Hush was started with `--safe-mode`.
pub fn asked_at_start<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> bool {
    args.into_iter().skip(1).any(|a| a.as_ref() == START_ARGUMENT)
}

/// Turns safe mode on in the config when the start arguments ask for it. Called before
/// the window is built, so the first page already loads without any gated feature.
///
/// This is the way back into an unusable window, so it never stops the app from
/// starting: when the config cannot be written, safe mode is held on for this run
/// instead, and the file is left for the next start to deal with.
pub fn apply_start_argument<S: AsRef<str>>(config: &Config, args: impl IntoIterator<Item = S>) {
    if !asked_at_start(args) || config.safe_mode() {
        return;
    }
    if let Err(error) = config.update(|c| c.set_safe_mode(true)) {
        eprintln!("hush: {START_ARGUMENT} could not be saved, safe mode is on for this run only: {error}");
        config.force_safe_mode();
    }
}

/// What switching safe mode did.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Switched {
    /// The flag changed.
    Changed,
    /// It already was what was asked for.
    Same,
    /// The user did not confirm turning it off.
    Declined,
}

/// Sets safe mode. Turning it off first asks `confirm`; turning it on asks nothing.
pub fn switch(config: &Config, on: bool, confirm: impl FnOnce() -> bool) -> std::io::Result<Switched> {
    if config.safe_mode() == on {
        return Ok(Switched::Same);
    }
    if config.safe_mode_forced() {
        // Held on because the config could not be written at start; it still says "off".
        return Err(std::io::Error::other("safe mode is held on for this run because the app config could not be saved"));
    }
    if !on && !confirm() {
        return Ok(Switched::Declined);
    }
    config.update(|c| c.set_safe_mode(on))?;
    Ok(Switched::Changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> (tempfile::TempDir, Config) {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::new(dir.path().join("config.json"));
        (dir, config)
    }

    /// The policies in `tauri.conf.json`: the strict ones, sent as they are in both states.
    fn shipped(key: &str) -> String {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        conf["app"]["security"][key].as_str().unwrap().to_string()
    }

    #[test]
    fn safe_mode_is_on_for_a_fresh_install_and_for_a_config_without_the_key() {
        let (dir, config) = config();
        assert!(config.safe_mode());
        // As written by 0.4.0.
        std::fs::write(dir.path().join("config.json"), r#"{"recent_vaults":[],"index_all_cores":true,"window_dark":true}"#).unwrap();
        assert!(config.get().index_all_cores);
        assert!(config.safe_mode());
    }

    #[test]
    fn an_unreadable_config_or_value_means_on() {
        let (dir, config) = config();
        let path = dir.path().join("config.json");
        for text in ["", "{not json", r#"{"safe_mode_off":"yes"}"#, r#"{"safe_mode_off":1}"#, r#"{"safe_mode_off":null}"#, "[]"] {
            std::fs::write(&path, text).unwrap();
            assert!(config.safe_mode(), "{text}");
            assert_eq!(config.require_unsafe(), Err(SafeModeOn), "{text}");
        }
        std::fs::write(&path, r#"{"safe_mode_off":true}"#).unwrap();
        assert!(!config.safe_mode());
    }

    #[test]
    fn a_gated_command_is_refused_while_on_and_served_while_off() {
        let (_dir, config) = config();
        assert_eq!(config.require_unsafe(), Err(SafeModeOn));
        config.update(|c| c.safe_mode_off = true).unwrap();
        assert_eq!(config.require_unsafe(), Ok(()));
        config.update(|c| c.safe_mode_off = false).unwrap();
        assert_eq!(config.require_unsafe(), Err(SafeModeOn));
    }

    #[test]
    fn the_flag_is_read_fresh_so_another_instance_can_change_it() {
        let (dir, config) = config();
        let other = Config::new(dir.path().join("config.json"));
        other.update(|c| c.safe_mode_off = true).unwrap();
        assert_eq!(config.require_unsafe(), Ok(()));
        other.update(|c| c.safe_mode_off = false).unwrap();
        assert_eq!(config.require_unsafe(), Err(SafeModeOn));
    }

    #[test]
    fn turning_off_asks_and_cancel_leaves_it_on() {
        let (_dir, config) = config();
        assert_eq!(switch(&config, false, || false).unwrap(), Switched::Declined);
        assert!(config.safe_mode());
        assert_eq!(switch(&config, false, || true).unwrap(), Switched::Changed);
        assert!(!config.safe_mode());
    }

    #[test]
    fn turning_on_asks_nothing() {
        let (_dir, config) = config();
        config.update(|c| c.safe_mode_off = true).unwrap();
        let asked = std::cell::Cell::new(false);
        let confirm = || {
            asked.set(true);
            false
        };
        assert_eq!(switch(&config, true, confirm).unwrap(), Switched::Changed);
        assert!(config.safe_mode());
        assert!(!asked.get());
    }

    #[test]
    fn switching_to_what_it_already_is_asks_nothing_and_changes_nothing() {
        let (_dir, config) = config();
        assert_eq!(switch(&config, true, || panic!("asked")).unwrap(), Switched::Same);
        config.update(|c| c.safe_mode_off = true).unwrap();
        assert_eq!(switch(&config, false, || panic!("asked")).unwrap(), Switched::Same);
        assert!(!config.safe_mode());
    }

    #[test]
    fn the_start_argument_is_found_after_the_program_name_only() {
        assert!(asked_at_start(["hush.exe", "--safe-mode"]));
        assert!(asked_at_start(["hush", "vault.hush", "--safe-mode"]));
        assert!(!asked_at_start(["hush"]));
        assert!(!asked_at_start(["--safe-mode"]));
        assert!(!asked_at_start(["hush", "--safe-mode=off", "--safemode", "safe-mode"]));
        assert!(!asked_at_start(Vec::<String>::new()));
    }

    #[test]
    fn starting_with_the_argument_turns_safe_mode_on_and_keeps_the_rest() {
        let (_dir, config) = config();
        config
            .update(|c| {
                c.safe_mode_off = true;
                c.index_all_cores = true;
            })
            .unwrap();
        apply_start_argument(&config, ["hush"]);
        assert!(!config.safe_mode());
        apply_start_argument(&config, ["hush", "--safe-mode"]);
        assert!(config.safe_mode());
        assert!(config.get().index_all_cores);
        // Already on: nothing to do, also without a config file.
        let (_other_dir, fresh) = self::config();
        apply_start_argument(&fresh, ["hush", "--safe-mode"]);
        assert!(fresh.safe_mode());
    }

    /// `--safe-mode` is the way back in, so a config that cannot be written must not
    /// stop the start: safe mode is on for the run.
    #[test]
    fn the_start_argument_holds_when_the_config_cannot_be_written() {
        let (dir, off) = self::config();
        off.update(|c| c.safe_mode_off = true).unwrap();
        let path = dir.path().join("config.json");
        // A directory where the lock file belongs: every write fails from here on.
        std::fs::remove_file(path.with_extension("json.lock")).unwrap();
        std::fs::create_dir(path.with_extension("json.lock")).unwrap();
        assert!(off.update(|c| c.safe_mode_off = false).is_err());

        apply_start_argument(&off, ["hush", "--safe-mode"]);
        assert!(off.safe_mode_forced());
        assert!(off.safe_mode());
        assert_eq!(off.require_unsafe(), Err(SafeModeOn));
        // Turning it off is refused, without asking; the file still says "off".
        assert!(switch(&off, false, || panic!("must not ask")).is_err());
        assert!(off.get().safe_mode_off);
    }

    /// #256: safe mode going on, by the switch or by the start argument, keeps the chosen
    /// theme but pauses it; going off again does not lift the pause.
    #[test]
    fn going_on_pauses_a_chosen_theme_and_going_off_does_not_bring_it_back() {
        for by_argument in [false, true] {
            let (_dir, config) = config();
            config
                .update(|c| {
                    c.safe_mode_off = true;
                    c.custom_theme = Some("night.css".into());
                })
                .unwrap();
            if by_argument {
                apply_start_argument(&config, ["hush", "--safe-mode"]);
            } else {
                assert_eq!(switch(&config, true, || unreachable!()).unwrap(), Switched::Changed);
            }
            let c = config.get();
            assert!(c.safe_mode() && c.custom_theme_paused, "{c:?}");
            assert_eq!(c.custom_theme.as_deref(), Some("night.css"));
            assert_eq!(switch(&config, false, || true).unwrap(), Switched::Changed);
            assert!(config.get().custom_theme_paused);
        }
        // Without a theme there is nothing to pause.
        let (_dir, config) = config();
        config.update(|c| c.safe_mode_off = true).unwrap();
        switch(&config, true, || unreachable!()).unwrap();
        assert!(!config.get().custom_theme_paused);
    }

    #[test]
    fn the_shipped_policies_are_strict_and_nothing_remote_is_allowed() {
        for key in ["csp", "devCsp"] {
            let csp = shipped(key);
            assert!(!csp.contains("https:"), "{key}: {csp}");
            for directive in ["style-src 'self' 'unsafe-inline'", "img-src 'self' data:", "font-src 'self' data:", "script-src 'self'", "object-src 'none'", "base-uri 'none'", "form-action 'none'", "frame-src 'none'"] {
                assert!(csp.split(';').any(|d| d.trim() == directive), "{key} lacks `{directive}`: {csp}");
            }
        }
    }

    /// Nothing in the app rewrites the policy of its pages (#262). The needles are put
    /// together here so this file does not hold them.
    #[test]
    fn no_source_file_touches_the_policy_of_a_page() {
        let needles = [["on_web_resource", "_request"].concat(), ["Content-Security", "-Policy"].concat()];
        let mut pending = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        let mut seen = 0;
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    seen += 1;
                    let text = std::fs::read_to_string(&path).unwrap();
                    for needle in &needles {
                        assert!(!text.contains(needle.as_str()), "{} names {needle}", path.display());
                    }
                }
            }
        }
        assert!(seen > 20, "walked {seen} files");
    }
}
