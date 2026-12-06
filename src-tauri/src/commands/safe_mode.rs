//! The Safe mode switch of Settings → Security (#255). The rules are in
//! [`crate::safe_mode`]; this is the part that needs the window.

use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use super::Result;
use crate::config::Config;
use crate::safe_mode::{self, Switched};

const TURN_OFF_TITLE: &str = "Turn off safe mode?";
const TURN_OFF_BUTTON: &str = "Turn off safe mode";

/// What the user is told before safe mode goes off. Facts from #255; shown in a native
/// dialog, which a stylesheet in the page cannot alter.
const TURN_OFF_TEXT: &str = "With safe mode on, Hush shows only its own code and styles, and never goes online for them.\n\n\
With safe mode off you can use custom themes: style files of your own that can change everything about how Hush looks. \
That has risks:\n\n\
• Hush can go online. A theme can load stylesheets, images and fonts from the internet.\n\
• A theme that does so can send what is on screen, including the text of your notes, to a server.\n\
• Custom styles can hide or imitate parts of Hush, including warnings and the “Safe mode off” marker.\n\n\
Only use themes you wrote or have read.\n\n\
If Hush becomes unusable, start it with --safe-mode to turn safe mode back on.";

/// Whether safe mode is on.
#[tauri::command(async)]
pub fn safe_mode(config: State<'_, Config>) -> bool {
    config.safe_mode()
}

/// Asks, in a native dialog, whether to turn safe mode off. Closing it is a no.
fn confirm_turning_off(app: &AppHandle, window: &WebviewWindow) -> bool {
    app.dialog()
        .message(TURN_OFF_TEXT)
        .title(TURN_OFF_TITLE)
        .kind(MessageDialogKind::Warning)
        .parent(window)
        .buttons(MessageDialogButtons::OkCancelCustom(TURN_OFF_BUTTON.into(), "Cancel".into()))
        .blocking_show()
}

/// Turns safe mode on or off and returns whether it is on afterwards. Turning it off
/// asks first; turning it on asks nothing. After a change the page loads again, because
/// its policy was fixed when it loaded: the caller saves pending edits before calling.
#[tauri::command(async)]
pub fn set_safe_mode(app: AppHandle, window: WebviewWindow, config: State<'_, Config>, on: bool) -> Result<bool> {
    let switched = safe_mode::switch(&config, on, || confirm_turning_off(&app, &window))?;
    if switched == Switched::Changed {
        // Not left to the page: turning it on must not leave a page running under the
        // relaxed policy.
        let _ = window.reload();
    }
    Ok(config.safe_mode())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dialog names each consequence #255 lists, and the way back.
    #[test]
    fn the_question_states_the_risks_and_the_way_back() {
        for fact in ["go online", "stylesheets, images and fonts", "text of your notes", "hide or imitate", "warnings", "--safe-mode"] {
            assert!(TURN_OFF_TEXT.contains(fact), "{fact}");
        }
        assert!(TURN_OFF_TEXT.contains(safe_mode::START_ARGUMENT));
    }
}
