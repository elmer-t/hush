//! The Safe mode switch of Settings → Security (#255). The rules are in
//! [`crate::safe_mode`]; this is the part that needs the window.

use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use super::Result;
use crate::config::Config;
use crate::safe_mode;

const TURN_OFF_TITLE: &str = "Turn off safe mode?";
const TURN_OFF_BUTTON: &str = "Turn off safe mode";

/// What the user is told before safe mode goes off. Facts from #255 and #262; shown in a
/// native dialog, which a stylesheet in the page cannot alter.
const TURN_OFF_TEXT: &str = "With safe mode on, Hush shows only its own code and styles.\n\n\
With safe mode off you can use custom themes: style files of your own that can change everything about how Hush looks. \
That has risks:\n\n\
• Custom styles can hide or imitate parts of Hush, including warnings and the “Safe mode off” marker.\n\
• Custom styles can make Hush unusable.\n\n\
A theme cannot make Hush go online: content from the internet is not loaded, with safe mode on or off.\n\n\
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
/// asks first; turning it on asks nothing. The page stays as it is: its policy is the
/// same in both states (#262), and it unloads gated features itself when told "on".
#[tauri::command(async)]
pub fn set_safe_mode(app: AppHandle, window: WebviewWindow, config: State<'_, Config>, on: bool) -> Result<bool> {
    safe_mode::switch(&config, on, || confirm_turning_off(&app, &window))?;
    Ok(config.safe_mode())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dialog names each risk that is left (#262), and the way back.
    #[test]
    fn the_question_states_the_risks_and_the_way_back() {
        for fact in ["hide or imitate", "warnings", "unusable", "cannot make Hush go online", "--safe-mode"] {
            assert!(TURN_OFF_TEXT.contains(fact), "{fact}");
        }
        // Nothing left of the policy that let a theme load remote content.
        for gone in ["can go online", "send what is on screen", "text of your notes"] {
            assert!(!TURN_OFF_TEXT.contains(gone), "{gone}");
        }
        assert!(TURN_OFF_TEXT.contains(safe_mode::START_ARGUMENT));
    }
}
