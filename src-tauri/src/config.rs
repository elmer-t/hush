//! App config kept outside any vault. It holds vault paths only, never content or key material.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const MAX_RECENT: usize = 10;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub recent_vaults: Vec<PathBuf>,
    /// The indexing job's model runs on every core instead of half of them. A choice
    /// for this machine, so it lives here rather than in a vault.
    #[serde(default)]
    pub index_all_cores: bool,
    /// Models made for the GPU run on the CPU even when this machine has a usable GPU
    /// (Settings → Indexing). Off by default, so a GPU is used when there is one.
    #[serde(default)]
    pub index_gpu_off: bool,
    /// Notes per second each model last embedded at on this machine, by model ID, for
    /// the estimate shown before switching models. Holds no vault data.
    #[serde(default)]
    pub index_rates: BTreeMap<String, f64>,
    /// SQLCipher wipes the memory it frees (Settings → Security, #153). Off by default
    /// because of its speed cost; read once at startup, so a change applies on restart.
    #[serde(default)]
    pub memory_security: bool,
    /// Whether the last run ended in the dark scheme, for the window's background before
    /// the page has loaded (#239). The theme choice itself lives in the webview's storage.
    #[serde(default)]
    pub window_dark: Option<bool>,
    /// The page's background (`--bg`, as `#rrggbb`) when the last run ended, for the same
    /// purpose (#254): a theme can give the page a background other than the built-in two.
    #[serde(default)]
    pub window_bg: Option<String>,
    /// Safe mode is off (#255): features that load user-supplied styles into the window
    /// are available, and the page's policy allows remote styles, images and fonts.
    /// Stored as "off" so that a missing key, as in a config written by an older Hush,
    /// means on. Per device: a vault must not be able to open this gate.
    #[serde(default)]
    pub safe_mode_off: bool,
    /// The custom theme in use (#256): the name of a file in `themes/` beside this
    /// config. A file name only, never a path. Per device, for the same reason.
    #[serde(default)]
    pub custom_theme: Option<String>,
    /// Safe mode went on while `custom_theme` was chosen: the choice is kept, but the
    /// theme is not applied again until the user has tried and kept it once more.
    #[serde(default)]
    pub custom_theme_paused: bool,
}

impl AppConfig {
    /// Loads the config; a missing or unreadable file gives the default.
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Writes to a temp file first so a crash never leaves a half-written config.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)
    }

    /// Moves `vault` to the front of the recent list.
    pub fn remember(&mut self, vault: &Path) {
        self.forget(vault);
        self.recent_vaults.insert(0, vault.to_path_buf());
        self.recent_vaults.truncate(MAX_RECENT);
    }

    pub fn forget(&mut self, vault: &Path) {
        self.recent_vaults.retain(|p| !same_path(p, vault));
    }
}

/// Windows paths are case-insensitive.
fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// The config file, as Tauri state. Several Hush processes can run at once (each on its
/// own vault) and share this file, so it is read fresh every time instead of cached,
/// and every change is a locked read-modify-write.
pub struct Config {
    path: PathBuf,
    /// Serialises updates within this process; the file lock does so across processes.
    writing: Mutex<()>,
    /// Safe mode held on for this run, whatever the file says (#255): set when
    /// `--safe-mode` was given and the file could not be written.
    safe_mode_forced: AtomicBool,
}

impl Config {
    pub fn new(path: PathBuf) -> Self {
        Self { path, writing: Mutex::new(()), safe_mode_forced: AtomicBool::new(false) }
    }

    /// Holds safe mode on until the app exits, without touching the file.
    pub fn force_safe_mode(&self) {
        self.safe_mode_forced.store(true, Ordering::SeqCst);
    }

    /// Whether [`Config::force_safe_mode`] was called in this run.
    pub fn safe_mode_forced(&self) -> bool {
        self.safe_mode_forced.load(Ordering::SeqCst)
    }

    /// Where the config file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The config as it is on disk now, including changes by other instances.
    pub fn get(&self) -> AppConfig {
        AppConfig::load(&self.path)
    }

    /// Applies `f` to the config as it is on disk and saves the result, holding an OS
    /// lock (`config.json.lock`) so a concurrent update by another instance is never lost.
    pub fn update(&self, f: impl FnOnce(&mut AppConfig)) -> io::Result<()> {
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let _lock = self.lock()?;
        let mut data = AppConfig::load(&self.path);
        f(&mut data);
        data.save(&self.path)
    }

    /// Blocks until no other process is updating the config. Released when dropped.
    fn lock(&self) -> io::Result<File> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("json.lock"))?;
        file.lock()?;
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remember_moves_to_front_dedupes_and_caps() {
        let mut config = AppConfig::default();
        for i in 0..12 {
            config.remember(Path::new(&format!("v{i}.hush")));
        }
        config.remember(Path::new("v5.hush"));
        assert_eq!(config.recent_vaults.len(), MAX_RECENT);
        assert_eq!(config.recent_vaults[0], Path::new("v5.hush"));
        assert_eq!(config.recent_vaults.iter().filter(|p| p.ends_with("v5.hush")).count(), 1);
        config.forget(Path::new("v5.hush"));
        assert_eq!(config.recent_vaults[0], Path::new("v11.hush"));
    }

    #[test]
    fn save_load_roundtrip_and_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.json");
        assert_eq!(AppConfig::load(&path), AppConfig::default());

        let mut config = AppConfig::default();
        config.remember(Path::new("a.hush"));
        config.save(&path).unwrap();
        assert_eq!(AppConfig::load(&path), config);

        fs::write(&path, "{ not json").unwrap();
        assert_eq!(AppConfig::load(&path), AppConfig::default());
    }

    #[test]
    fn concurrent_updates_from_two_instances_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        // Two `Config`s on one file stand in for two processes.
        let a = Config::new(path.clone());
        let b = Config::new(path.clone());
        std::thread::scope(|s| {
            for (config, name) in [(&a, "a"), (&b, "b")] {
                s.spawn(move || {
                    for i in 0..5 {
                        config.update(|c| c.remember(Path::new(&format!("{name}{i}.hush")))).unwrap();
                    }
                });
            }
        });
        let recent = a.get().recent_vaults;
        assert_eq!(recent.len(), MAX_RECENT);
        for name in ["a", "b"] {
            for i in 0..5 {
                assert!(recent.contains(&PathBuf::from(format!("{name}{i}.hush"))), "{name}{i} was lost");
            }
        }
        assert_eq!(b.get(), a.get(), "each instance sees the other's changes");
    }
}
