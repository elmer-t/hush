//! `hush --safe-mode` (#255, #264): the way back into a window that a custom theme has
//! made unusable. It skips the custom theme for this run only. It writes nothing: the
//! stored choice stays, and the next start without the argument applies it again.
//!
//! Until #264 safe mode was also a switch in Settings → Security that gated custom
//! themes. The page's policy is strict whatever the setting (#262), so the switch only
//! duplicated the theme picker's "None" and was removed. See docs/decisions.md, Safe mode.

use crate::config::Config;

/// The start argument that skips the custom theme for this run.
pub const START_ARGUMENT: &str = "--safe-mode";

/// Whether Hush was started with `--safe-mode`.
pub fn asked_at_start<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> bool {
    args.into_iter().skip(1).any(|a| a.as_ref() == START_ARGUMENT)
}

/// Marks this run as started in safe mode when the start arguments ask for it. Called
/// before the window is built, so the first page already starts without the theme.
/// Touches no file, so nothing about it can fail.
pub fn apply_start_argument<S: AsRef<str>>(config: &Config, args: impl IntoIterator<Item = S>) {
    if asked_at_start(args) {
        config.skip_theme_this_run();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> (tempfile::TempDir, Config) {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::new(dir.path().join("config.json"));
        (dir, config)
    }

    /// The policies in `tauri.conf.json`: the strict ones, sent as they are.
    fn shipped(key: &str) -> String {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        conf["app"]["security"][key].as_str().unwrap().to_string()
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

    /// #264: the argument skips the theme for the run and changes nothing on disk.
    #[test]
    fn the_start_argument_skips_the_theme_for_this_run_and_writes_nothing() {
        let (dir, config) = config();
        config.update(|c| c.custom_theme = Some("night.css".into())).unwrap();
        let before = std::fs::read(dir.path().join("config.json")).unwrap();

        apply_start_argument(&config, ["hush"]);
        assert!(!config.theme_skipped());

        apply_start_argument(&config, ["hush", "--safe-mode"]);
        assert!(config.theme_skipped());
        assert_eq!(std::fs::read(dir.path().join("config.json")).unwrap(), before);
        assert_eq!(config.get().custom_theme.as_deref(), Some("night.css"));

        // The next run, without the argument, is a new `Config`.
        let next = Config::new(dir.path().join("config.json"));
        apply_start_argument(&next, ["hush"]);
        assert!(!next.theme_skipped());
    }

    /// `--safe-mode` is the way back in, so a config that cannot be read or written must
    /// not stop it.
    #[test]
    fn the_start_argument_works_when_the_config_cannot_be_written() {
        let (dir, config) = config();
        let path = dir.path().join("config.json");
        std::fs::create_dir(path.with_extension("json.lock")).unwrap();
        assert!(config.update(|c| c.index_all_cores = true).is_err());
        std::fs::write(&path, "{not json").unwrap();
        apply_start_argument(&config, ["hush", "--safe-mode"]);
        assert!(config.theme_skipped());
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
