//! Custom themes (#256), for Settings → General → Theme and for the workspace, which
//! applies the kept theme after unlock. The rules are in [`crate::themes`]; every
//! command but the state and "no theme" is refused while safe mode is on.

use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use super::Result;
use crate::config::Config;
use crate::themes::{ThemeError, ThemeState};

/// Whether custom themes are available, the theme files, and the stored choice.
#[tauri::command(async)]
pub fn theme_state(config: State<'_, Config>) -> ThemeState {
    config.theme_state()
}

/// The text of a theme, by file name. The page has no file access of its own.
#[tauri::command(async)]
pub fn read_theme(config: State<'_, Config>, name: String) -> Result<String> {
    Ok(config.read_theme(&name)?)
}

/// Stores the theme the user kept; `null` stores that there is none.
#[tauri::command(async)]
pub fn keep_theme(config: State<'_, Config>, name: Option<String>) -> Result<()> {
    Ok(config.keep_theme(name.as_deref())?)
}

/// Writes `starter.css` (or the next free name) and returns the name.
#[tauri::command(async)]
pub fn create_starter_theme(config: State<'_, Config>) -> Result<String> {
    Ok(config.create_starter_theme()?)
}

/// Shows the themes folder in the system's file manager.
#[tauri::command(async)]
pub fn open_themes_folder(app: AppHandle, config: State<'_, Config>) -> Result<()> {
    let dir = config.themes_folder()?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| ThemeError::Io(std::io::Error::other(e.to_string())))?;
    Ok(())
}
