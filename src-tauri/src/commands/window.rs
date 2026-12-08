//! Showing the main window on start (#239).
//!
//! The window is built here in code, not from `app.windows` in `tauri.conf.json`. That
//! began with a per-page policy for safe mode (#255), which is gone (#262); the policy is
//! the one in `tauri.conf.json`.
//!
//! The window is created hidden, so the
//! window-state plugin restores its size and position before anyone sees it. The
//! frontend calls `window_ready` once its first render is in the DOM. Until the page
//! paints, the window shows its background colour, which is set here to the theme's.
//!
//! The theme is chosen in the webview's `localStorage`, which can't be read before the
//! page loads. So the frontend reports the scheme it resolved and the background the
//! page has in it (`set_window_scheme`), and both are kept in the app config for the
//! next start.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::window::Color;
use tauri::{App, AppHandle, Manager, State, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

use super::Result;
use crate::config::Config;

/// How long the frontend gets to ask for the window before it is shown anyway, so a
/// frontend that fails to load never leaves a process without a window.
const SHOW_FALLBACK: Duration = Duration::from_secs(3);

/// `--bg` in `src/app.css`, light and dark; a test keeps them equal. Used until the page
/// has reported its own background once (a first run), and when it reports none.
const BG_LIGHT: (u8, u8, u8) = (0xf6, 0xf6, 0xf3);
const BG_DARK: (u8, u8, u8) = (0x11, 0x13, 0x12);

pub const MAIN_WINDOW: &str = "main";

/// What the window-state plugin keeps between runs. Not `FULLSCREEN`: full screen (#266)
/// is never restored, so a start always shows a normal window.
pub const KEPT_STATE: StateFlags = StateFlags::SIZE.union(StateFlags::POSITION).union(StateFlags::MAXIMIZED);

/// Called when the window is asked to close. The window-state plugin stores the size the
/// window has then, which in full screen is the monitor's: the next start would open at
/// it (#266). So full screen is left first, which puts back the size, position and
/// maximised state from before, and that is stored.
pub fn leave_full_screen(window: &Window) {
    if !window.is_fullscreen().unwrap_or(false) {
        return;
    }
    let _ = window.set_fullscreen(false);
    let _ = window.app_handle().save_window_state(KEPT_STATE);
}

/// Builds the main window: hidden until the page has rendered (#239) and no native file
/// drop (the page handles drags itself). Its pages get the policy of `tauri.conf.json`
/// as it is (#262).
pub fn build(app: &App) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::default())
        .title("Hush")
        .visible(false)
        .disable_drag_drop_handler()
        .inner_size(1280.0, 800.0)
        .min_inner_size(800.0, 500.0)
        .build()
}

/// Whether the main window has been shown since the app started.
#[derive(Default)]
pub struct StartupWindow {
    shown: AtomicBool,
}

impl StartupWindow {
    /// True for the first caller only. The page reloads on lock and asks again; a second
    /// show would pull a window the user had put in the background to the front.
    fn claim(&self) -> bool {
        !self.shown.swap(true, Ordering::SeqCst)
    }
}

/// `#rrggbb` as a colour; `None` for anything else.
fn parse_hex(text: &str) -> Option<(u8, u8, u8)> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some((part(0)?, part(2)?, part(4)?))
}

/// The window's background: the one the page reported, else the built-in one of the scheme.
fn window_color(reported: Option<&str>, dark: bool) -> Color {
    let (r, g, b) = reported.and_then(parse_hex).unwrap_or(if dark { BG_DARK } else { BG_LIGHT });
    Color(r, g, b, 255)
}

/// Keeps the scheme and the page's background for the next start. A background that is
/// not `#rrggbb` is not stored, so the built-in one of the scheme is used then.
fn remember(config: &Config, dark: bool, reported: Option<&str>) -> std::io::Result<()> {
    let bg = reported.filter(|text| parse_hex(text).is_some()).map(str::to_ascii_lowercase);
    let stored = config.get();
    if stored.window_dark == Some(dark) && stored.window_bg == bg {
        return Ok(());
    }
    config.update(|c| {
        c.window_dark = Some(dark);
        c.window_bg = bg;
    })
}

fn show_once(app: &AppHandle) {
    if !app.state::<StartupWindow>().claim() {
        return;
    }
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Called in `setup`, while the window is still hidden: gives it the background the last
/// run ended with (that of the OS scheme on a first start), and starts the fallback.
pub fn prepare(app: &AppHandle, stored_dark: Option<bool>, stored_bg: Option<&str>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let dark = stored_dark.unwrap_or_else(|| matches!(window.theme(), Ok(Theme::Dark)));
        // A stored background belongs to the stored scheme; without one there is none.
        let reported = stored_dark.and(stored_bg);
        let _ = window.set_background_color(Some(window_color(reported, dark)));
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SHOW_FALLBACK);
        show_once(&app);
    });
}

/// The frontend's first render is in the DOM: the window can be shown.
#[tauri::command]
pub fn window_ready(app: AppHandle) {
    show_once(&app);
}

/// The frontend resolved its scheme, or its tokens changed (at start, and on every later
/// change). `background` is the page's `--bg` as `#rrggbb`. The window's background
/// follows, and both are stored for the next start.
#[tauri::command(async)]
pub fn set_window_scheme(
    window: WebviewWindow,
    config: State<'_, Config>,
    dark: bool,
    background: Option<String>,
) -> Result<()> {
    let _ = window.set_background_color(Some(window_color(background.as_deref(), dark)));
    remember(&config, dark, background.as_deref())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_claim_shows_the_window() {
        let startup = StartupWindow::default();
        assert!(startup.claim());
        assert!(!startup.claim());
        assert!(!startup.claim());
    }

    #[test]
    fn reads_only_six_digit_hex() {
        assert_eq!(parse_hex("#F6f6f3"), Some((0xf6, 0xf6, 0xf3)));
        for bad in ["", "#fff", "f6f6f3", "#f6f6f3ff", "#gggggg", "rgb(1, 2, 3)", "#f6f6f\u{e9}"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_window_gets_the_reported_background_or_the_one_of_the_scheme() {
        let rgb = |c: Color| (c.0, c.1, c.2, c.3);
        assert_eq!(rgb(window_color(Some("#102030"), false)), (0x10, 0x20, 0x30, 255));
        assert_eq!(rgb(window_color(Some("#102030"), true)), (0x10, 0x20, 0x30, 255));
        assert_eq!(rgb(window_color(None, true)), (BG_DARK.0, BG_DARK.1, BG_DARK.2, 255));
        assert_eq!(rgb(window_color(Some("oklch(0.2 0 0)"), false)), (BG_LIGHT.0, BG_LIGHT.1, BG_LIGHT.2, 255));
    }

    /// After the page reports a `--bg`, the stored value is that colour (#254).
    #[test]
    fn the_reported_background_is_stored_with_the_scheme() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::new(dir.path().join("config.json"));
        remember(&config, true, Some("#1B1E1D")).unwrap();
        assert_eq!(config.get().window_dark, Some(true));
        assert_eq!(config.get().window_bg.as_deref(), Some("#1b1e1d"));

        // A value the window can't use is not kept: the next start uses the scheme's own.
        remember(&config, false, Some("red")).unwrap();
        assert_eq!(config.get().window_dark, Some(false));
        assert_eq!(config.get().window_bg, None);

        remember(&config, false, None).unwrap();
        assert_eq!(config.get().window_bg, None);
    }

    #[test]
    fn a_config_without_a_background_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"recent_vaults":[],"window_dark":true}"#).unwrap();
        let config = Config::new(path);
        assert_eq!(config.get().window_dark, Some(true));
        assert_eq!(config.get().window_bg, None);
    }

    fn hex((r, g, b): (u8, u8, u8)) -> String {
        format!("--bg: #{r:02x}{g:02x}{b:02x};")
    }

    /// The window's background is the page's, or the first frame differs from the rest.
    #[test]
    fn the_backgrounds_are_the_ones_in_app_css() {
        let css = include_str!("../../../src/app.css");
        let values: Vec<&str> = css.lines().map(str::trim).filter(|l| l.starts_with("--bg:")).collect();
        // Light once; dark twice (chosen, and following the OS).
        assert_eq!(values, [hex(BG_LIGHT), hex(BG_DARK), hex(BG_DARK)]);
    }
}
