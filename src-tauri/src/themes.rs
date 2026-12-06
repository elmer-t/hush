//! Custom themes (#256): style files of the user's own, in `themes/` beside
//! `config.json`. Per device and outside any vault, so a vault someone hands you
//! cannot restyle your Hush. Available only while safe mode is off
//! ([`crate::safe_mode`]): the methods on [`Config`] below are the only way in for
//! commands, and none of them reads or writes the folder while safe mode is on.
//!
//! The page gets a theme's text through `read_theme` and no file access of its own.
//! Fonts and images the theme names in the folder are put into that text
//! ([`crate::theme_files`]); the page's policy loads nothing else, from anywhere.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::Config;
use crate::safe_mode::SafeModeOn;
use crate::theme_files;

/// The folder's name, beside `config.json`.
pub const FOLDER: &str = "themes";
/// The largest theme the page is given, counted with its fonts and images embedded
/// (#262): a font family in four weights is 1 to 2 MB as base64. Beyond this it is a
/// mistake or an attack.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// What a theme file's name ends with, in any case.
const EXTENSION: &str = ".css";
/// The starter theme's name, without the extension.
const STARTER: &str = "starter";
/// Names Windows keeps for devices, whatever extension follows: opening `NUL.css`
/// opens the device, not a file.
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4",
    "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];
/// The app's own stylesheet: the starter theme lists the tokens it declares.
const APP_CSS: &str = include_str!("../../src/app.css");

/// Why a theme was not listed, read, kept or made.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    /// Not a bare `*.css` file name; see [`is_theme_name`].
    #[error("“{0}” is not the name of a theme file")]
    BadName(String),
    /// No such file, not a file, or a link that leads out of the folder.
    #[error("the theme “{0}” is not in the themes folder")]
    Missing(String),
    /// Over [`MAX_BYTES`], alone or with the files it brings.
    #[error("the theme “{0}” is larger than 20 MB with its fonts and images")]
    TooLarge(String),
    /// Not UTF-8.
    #[error("the theme “{0}” is not text (UTF-8)")]
    NotText(String),
    /// The folder or a file in it could not be read or written.
    #[error("could not use the themes folder: {0}")]
    Io(#[from] io::Error),
    /// Themes are a gated feature (#255).
    #[error(transparent)]
    SafeModeOn(#[from] SafeModeOn),
}

/// What Settings → General → Theme shows.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeState {
    /// Custom themes are off while this is true.
    pub safe_mode: bool,
    /// The theme files, by name. Empty while safe mode is on: the folder is not read then.
    pub themes: Vec<String>,
    /// The stored choice.
    pub chosen: Option<String>,
    /// The choice is not applied until the user has tried and kept it again.
    pub paused: bool,
    /// Where the files go, for the user to read.
    pub folder: String,
}

impl Config {
    /// The themes folder of this config.
    fn themes(&self) -> PathBuf {
        folder(self.path())
    }

    /// The state for Settings. A folder that cannot be read lists no themes.
    pub fn theme_state(&self) -> ThemeState {
        let safe_mode = self.safe_mode();
        let dir = self.themes();
        let config = self.get();
        ThemeState {
            safe_mode,
            themes: if safe_mode { Vec::new() } else { list(&dir).unwrap_or_default() },
            chosen: config.custom_theme,
            paused: config.custom_theme_paused,
            folder: dir.to_string_lossy().into_owned(),
        }
    }

    /// The text of theme `name`. Refused while safe mode is on.
    pub fn read_theme(&self, name: &str) -> Result<String, ThemeError> {
        self.require_unsafe()?;
        read(&self.themes(), name)
    }

    /// Stores `name` as the theme in use, after the user kept it; `None` stores that
    /// there is none, which is allowed with safe mode on as well.
    pub fn keep_theme(&self, name: Option<&str>) -> Result<(), ThemeError> {
        if let Some(name) = name {
            // Only a theme that can be read now is kept.
            self.read_theme(name)?;
        }
        self.update(|c| {
            c.custom_theme = name.map(str::to_string);
            c.custom_theme_paused = false;
        })?;
        Ok(())
    }

    /// Writes the starter theme and returns its name. Refused while safe mode is on.
    pub fn create_starter_theme(&self) -> Result<String, ThemeError> {
        self.require_unsafe()?;
        create_starter(&self.themes())
    }

    /// The themes folder, made if it was not there, for opening in the file manager.
    /// Refused while safe mode is on.
    pub fn themes_folder(&self) -> Result<PathBuf, ThemeError> {
        self.require_unsafe()?;
        let dir = self.themes();
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }
}

/// The themes folder that belongs to the config at `config_path`.
pub fn folder(config_path: &Path) -> PathBuf {
    config_path.parent().unwrap_or(Path::new("")).join(FOLDER)
}

/// Whether `name` is a bare `*.css` file name: no folder, no drive or stream (`:`), no
/// `..`, nothing hidden, no Windows device name. The only kind of name a theme is ever
/// read by.
pub fn is_theme_name(name: &str) -> bool {
    let stem_len = name.len().saturating_sub(EXTENSION.len());
    // Windows takes the part before the first dot, without trailing spaces, as the device.
    let device = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    name.len() <= 255
        && !DEVICE_NAMES.contains(&device.as_str())
        && stem_len > 0
        && name.is_char_boundary(stem_len)
        && name[stem_len..].eq_ignore_ascii_case(EXTENSION)
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
}

/// The theme files in `dir`, by name. A folder that does not exist yet holds none.
pub fn list(dir: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| is_theme_name(name) && inside(dir, name).is_some_and(|path| path.is_file()))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// The real path of `name` in `dir`, when that path is a direct child of the real
/// `dir`: a link that leads out of the folder gives `None`, and so does a missing file.
fn inside(dir: &Path, name: &str) -> Option<PathBuf> {
    let dir = fs::canonicalize(dir).ok()?;
    let path = fs::canonicalize(dir.join(name)).ok()?;
    (path.parent() == Some(dir.as_path())).then_some(path)
}

/// The text of theme `name` in `dir`.
pub fn read(dir: &Path, name: &str) -> Result<String, ThemeError> {
    if !is_theme_name(name) {
        return Err(ThemeError::BadName(name.to_string()));
    }
    let missing = || ThemeError::Missing(name.to_string());
    let path = inside(dir, name).ok_or_else(missing)?;
    // One handle for the checks and the read, so they are about the same file. The path
    // was resolved a moment ago; someone who can swap files in this folder between the
    // two steps can also just write a theme into it, so that gap is left.
    let file = fs::File::open(&path).map_err(|_| missing())?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(missing());
    }
    if meta.len() > MAX_BYTES {
        return Err(ThemeError::TooLarge(name.to_string()));
    }
    // One byte past the cap is enough to know the file grew since it was measured.
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    io::Read::read_to_end(&mut io::Read::take(file, MAX_BYTES + 1), &mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ThemeError::TooLarge(name.to_string()));
    }
    let css = String::from_utf8(bytes).map_err(|_| ThemeError::NotText(name.to_string()))?;
    // The fonts and images it names in the folder go into the text (#262): the page
    // loads nothing from disk or from the internet.
    theme_files::embed(&css, dir, MAX_BYTES).map_err(|_| ThemeError::TooLarge(name.to_string()))
}

/// The tokens declared in the blocks of `css` that open with exactly `selector {`.
fn tokens(css: &str, selector: &str) -> Vec<(String, String)> {
    let opening = format!("{selector} {{");
    let mut found: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    let mut pending: Option<String> = None;
    for line in css.lines() {
        let text = line.trim();
        if !inside {
            inside = text == opening;
            continue;
        }
        if text == "}" {
            inside = false;
            pending = None;
            continue;
        }
        let declaration = match pending.take() {
            Some(start) => format!("{start} {text}"),
            None if text.starts_with("--") => text.to_string(),
            None => continue,
        };
        if !declaration.ends_with(';') {
            pending = Some(declaration);
            continue;
        }
        if let Some((name, value)) = declaration.trim_end_matches(';').split_once(':') {
            let (name, value) = (name.trim().to_string(), value.trim().to_string());
            match found.iter_mut().find(|(known, _)| *known == name) {
                Some(entry) => entry.1 = value,
                None => found.push((name, value)),
            }
        }
    }
    found
}

/// A theme that changes nothing: every token of the app with its built-in value, light
/// and dark, each commented out. Made from the app's stylesheet, so it lists them all.
pub fn starter_text() -> String {
    let block = |selector: &str| {
        tokens(APP_CSS, selector).iter().map(|(name, value)| format!("  /* {name}: {value}; */\n")).collect::<String>()
    };
    format!(
        "/* A Hush theme. Remove the comment marks around a line and change its value.\n   \
         Save, then press Reload in Settings → General → Theme.\n   \
         Rules for parts of the app go below the tokens, for example:\n     \
         [data-hush=\"note-row\"] {{ border-radius: 0; }}\n   \
         What each token colours, and the data-hush names: docs/theming.md in Hush's source.\n   \
         If Hush becomes unusable, start it with --safe-mode. */\n\n\
         /* Light, and everything that is the same in both. */\n:root {{\n{}}}\n\n\
         /* Dark: only what differs. */\n:root[data-theme=\"dark\"] {{\n{}}}\n",
        block(":root"),
        block(":root[data-theme=\"dark\"]"),
    )
}

/// Writes the starter theme into `dir` and returns its file name: `starter.css`, or
/// `starter-2.css` and so on when that exists. Never overwrites a file.
pub fn create_starter(dir: &Path) -> Result<String, ThemeError> {
    fs::create_dir_all(dir)?;
    let text = starter_text();
    for n in 1..1000 {
        let name = if n == 1 { format!("{STARTER}{EXTENSION}") } else { format!("{STARTER}-{n}{EXTENSION}") };
        match fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Ok(mut file) => {
                io::Write::write_all(&mut file, text.as_bytes())?;
                return Ok(name);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::Error::other("too many starter themes").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn themes() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = folder(&root.path().join("config.json"));
        fs::create_dir_all(&dir).unwrap();
        (root, dir)
    }

    fn config(off: bool) -> (tempfile::TempDir, Config, PathBuf) {
        let (root, dir) = themes();
        let config = Config::new(root.path().join("config.json"));
        config.update(|c| c.safe_mode_off = off).unwrap();
        fs::write(dir.join("night.css"), ":root { --bg: black; }").unwrap();
        (root, config, dir)
    }

    #[test]
    fn with_safe_mode_on_everything_about_themes_is_refused() {
        let (_root, config, dir) = config(false);
        assert!(matches!(config.read_theme("night.css"), Err(ThemeError::SafeModeOn(_))));
        assert!(matches!(config.keep_theme(Some("night.css")), Err(ThemeError::SafeModeOn(_))));
        assert!(matches!(config.create_starter_theme(), Err(ThemeError::SafeModeOn(_))));
        assert!(matches!(config.themes_folder(), Err(ThemeError::SafeModeOn(_))));
        assert!(!dir.join("starter.css").exists());
        let state = config.theme_state();
        assert!(state.safe_mode && state.themes.is_empty() && state.chosen.is_none());
        // A config that cannot be read means safe mode on.
        fs::write(config.path(), "{not json").unwrap();
        assert!(matches!(config.read_theme("night.css"), Err(ThemeError::SafeModeOn(_))));
    }

    #[test]
    fn with_safe_mode_off_a_theme_is_read_kept_and_dropped() {
        let (_root, config, dir) = config(true);
        assert_eq!(config.read_theme("night.css").unwrap(), ":root { --bg: black; }");
        assert_eq!(config.theme_state().themes, ["night.css"]);
        assert_eq!(config.theme_state().folder, dir.to_string_lossy());

        config.keep_theme(Some("night.css")).unwrap();
        assert_eq!(config.theme_state().chosen.as_deref(), Some("night.css"));
        // Only a readable theme is kept, and the choice is a file name, never a path.
        assert!(matches!(config.keep_theme(Some("gone.css")), Err(ThemeError::Missing(_))));
        assert!(matches!(config.keep_theme(Some("../config.json")), Err(ThemeError::BadName(_))));
        assert_eq!(config.get().custom_theme.as_deref(), Some("night.css"));

        // Keeping it again lifts a pause.
        config.update(|c| c.custom_theme_paused = true).unwrap();
        assert!(config.theme_state().paused);
        config.keep_theme(Some("night.css")).unwrap();
        assert!(!config.theme_state().paused);

        config.keep_theme(None).unwrap();
        assert_eq!(config.get().custom_theme, None);
        assert_eq!(config.create_starter_theme().unwrap(), "starter.css");
        assert_eq!(config.themes_folder().unwrap(), dir);
    }

    #[test]
    fn dropping_the_theme_works_with_safe_mode_on() {
        let (_root, config, _dir) = config(true);
        config.keep_theme(Some("night.css")).unwrap();
        config.update(|c| c.set_safe_mode(true)).unwrap();
        let state = config.theme_state();
        assert_eq!((state.chosen.as_deref(), state.paused), (Some("night.css"), true));
        config.keep_theme(None).unwrap();
        let c = config.get();
        assert_eq!((c.custom_theme, c.custom_theme_paused), (None, false));
    }

    #[test]
    fn the_folder_is_beside_the_config() {
        assert_eq!(folder(Path::new("/a/b/config.json")), Path::new("/a/b/themes"));
    }

    #[test]
    fn only_a_bare_css_file_name_is_a_theme_name() {
        for good in ["a.css", "My theme.css", "night-2.CSS", "ünï.css", "console.css", "com10.css", "nully.css"] {
            assert!(is_theme_name(good), "{good}");
        }
        let long = format!("{}.css", "a".repeat(300));
        for bad in [
            "", ".css", "a", "a.txt", "a.css.txt", "../config.json", "..\\a.css", "../a.css", "sub/a.css", "sub\\a.css", "/etc/a.css",
            "C:\\a.css", "C:a.css", "a..css", ".hidden.css", "a\0.css", "a\n.css", long.as_str(), "a.css:stream", "a.css:stream.css", "NUL.css",
            "con.css", "COM1.css", "lpt9.tar.css", "aux .css",
        ] {
            assert!(!is_theme_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn reads_a_theme_and_lists_only_theme_files() {
        let (_root, dir) = themes();
        fs::write(dir.join("b.css"), ":root { --bg: red; }").unwrap();
        fs::write(dir.join("A.css"), "").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        fs::create_dir(dir.join("folder.css")).unwrap();
        assert_eq!(list(&dir).unwrap(), ["A.css", "b.css"]);
        assert_eq!(read(&dir, "b.css").unwrap(), ":root { --bg: red; }");
    }

    #[test]
    fn a_folder_that_is_not_there_holds_no_themes() {
        let (root, _dir) = themes();
        assert!(list(&root.path().join("nowhere")).unwrap().is_empty());
        assert!(matches!(read(&root.path().join("nowhere"), "a.css"), Err(ThemeError::Missing(_))));
    }

    #[test]
    fn refuses_names_that_leave_the_folder_or_are_not_css() {
        let (root, dir) = themes();
        fs::write(root.path().join("config.json"), "{}").unwrap();
        fs::write(root.path().join("outside.css"), "x").unwrap();
        let absolute = root.path().join("outside.css");
        for name in ["../config.json", "../outside.css", absolute.to_str().unwrap(), "config.json", "a.txt", "folder/a.css"] {
            assert!(matches!(read(&dir, name), Err(ThemeError::BadName(_))), "{name}");
        }
        assert!(matches!(read(&dir, "missing.css"), Err(ThemeError::Missing(_))));
        fs::create_dir(dir.join("folder.css")).unwrap();
        assert!(matches!(read(&dir, "folder.css"), Err(ThemeError::Missing(_))));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_link_that_leads_out_of_the_folder() {
        let (root, dir) = themes();
        fs::write(root.path().join("secret.css"), "secret").unwrap();
        std::os::unix::fs::symlink(root.path().join("secret.css"), dir.join("link.css")).unwrap();
        assert!(matches!(read(&dir, "link.css"), Err(ThemeError::Missing(_))));
        assert!(list(&dir).unwrap().is_empty());
        // A link that stays inside the folder is just another name for a theme.
        fs::write(dir.join("real.css"), "real").unwrap();
        std::os::unix::fs::symlink(dir.join("real.css"), dir.join("alias.css")).unwrap();
        assert_eq!(read(&dir, "alias.css").unwrap(), "real");
    }

    #[test]
    fn refuses_a_file_over_the_cap_and_one_that_is_not_text() {
        let (_root, dir) = themes();
        fs::write(dir.join("fits.css"), vec![b' '; MAX_BYTES as usize]).unwrap();
        fs::write(dir.join("big.css"), vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        fs::write(dir.join("binary.css"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(read(&dir, "fits.css").is_ok());
        assert!(matches!(read(&dir, "big.css"), Err(ThemeError::TooLarge(_))));
        assert!(matches!(read(&dir, "binary.css"), Err(ThemeError::NotText(_))));
    }

    /// #262: a theme brings its fonts and images as files in the folder.
    #[test]
    fn a_theme_is_read_with_the_files_it_names_embedded() {
        let (root, dir) = themes();
        fs::create_dir_all(dir.join("ocean")).unwrap();
        fs::write(dir.join("ocean/wave.png"), b"PNG!").unwrap();
        fs::write(root.path().join("config.json"), b"{}").unwrap();
        fs::write(dir.join("ocean.css"), "a { background: url(ocean/wave.png), url(../config.json), url(https://example.com/a.png) }").unwrap();
        assert_eq!(
            read(&dir, "ocean.css").unwrap(),
            "a { background: url(\"data:image/png;base64,UE5HIQ==\"), url(../config.json), url(https://example.com/a.png) }"
        );
        // With its files a theme can pass the cap that its own text is under.
        fs::write(dir.join("ocean/huge.png"), vec![0u8; MAX_BYTES as usize + 1]).unwrap();
        fs::write(dir.join("huge.css"), "a { background: url(ocean/huge.png) }").unwrap();
        assert!(matches!(read(&dir, "huge.css"), Err(ThemeError::TooLarge(_))));
    }

    /// Every token docs/theming.md names is in the starter, commented out, and the
    /// starter as written changes nothing.
    #[test]
    fn the_starter_lists_every_documented_token_and_changes_nothing() {
        let text = starter_text();
        let docs = include_str!("../../docs/theming.md");
        let mut documented = 0;
        for cell in docs.split('`').skip(1).step_by(2) {
            let is_token = cell.starts_with("--") && cell[2..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            // `--graph-1` … `--graph-12` are written as a range in the docs.
            if !is_token || cell.ends_with('-') {
                continue;
            }
            documented += 1;
            assert!(text.contains(&format!("/* {cell}: ")), "{cell} is not in the starter");
        }
        assert!(documented > 60, "{documented} tokens found in docs/theming.md");
        assert!(text.contains("/* --bg: #f6f6f3; */"), "{text}");
        assert!(text.contains(":root[data-theme=\"dark\"] {\n  /* --"));
        // Outside comments nothing is declared.
        let mut bare = String::new();
        let mut rest = text.as_str();
        while let Some(start) = rest.find("/*") {
            bare.push_str(&rest[..start]);
            rest = &rest[start + rest[start..].find("*/").expect("closed comment") + 2..];
        }
        bare.push_str(rest);
        assert!(!bare.contains("--"), "{bare}");
        assert!(!bare.contains(';'), "{bare}");
    }

    #[test]
    fn the_starter_never_overwrites_a_file() {
        let (_root, dir) = themes();
        fs::remove_dir(&dir).unwrap();
        assert_eq!(create_starter(&dir).unwrap(), "starter.css");
        fs::write(dir.join("starter.css"), "mine").unwrap();
        assert_eq!(create_starter(&dir).unwrap(), "starter-2.css");
        assert_eq!(fs::read_to_string(dir.join("starter.css")).unwrap(), "mine");
        assert_eq!(read(&dir, "starter-2.css").unwrap(), starter_text());
    }
}
