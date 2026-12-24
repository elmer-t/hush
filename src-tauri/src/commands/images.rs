//! Images in notes (#323): storing a pasted, dropped or chosen picture and reading it
//! back. The bytes travel as raw IPC bodies, never as JSON numbers or base64, and
//! never through a file: an image is note content.

use std::path::PathBuf;

use tauri::State;
use tauri::ipc::{InvokeBody, Request, Response};

use super::Result;
use crate::db::{self, ImageInfo, StoredImage};
use crate::session::Session;

/// The request header that carries the wanted name of a raw image body,
/// percent-encoded (a header holds ASCII only).
pub const NAME_HEADER: &str = "x-image-name";

/// `text` with every `%XX` replaced by its byte. What is not valid UTF-8 afterwards is
/// replaced; the name is cleaned further when the image is stored.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        // Two hex digits, checked as such: `from_str_radix` alone would take a sign.
        let hex = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Stores the image in the request's raw body (a paste or a drop) under the name in
/// [`NAME_HEADER`], and answers with the name to embed.
#[tauri::command(async)]
pub fn store_image(session: State<'_, Session>, request: Request<'_>) -> Result<StoredImage> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(db::Error::UnsupportedImage.into());
    };
    let wanted = request.headers().get(NAME_HEADER).and_then(|v| v.to_str().ok()).map(percent_decode).unwrap_or_default();
    Ok(session.with_vault(|v| v.store_image(&wanted, bytes))?)
}

/// Stores the image file at `path` (chosen in the file dialog) under its file name.
#[tauri::command(async)]
pub fn store_image_file(session: State<'_, Session>, path: PathBuf) -> Result<StoredImage> {
    // Read before the vault is taken: a slow drive must not hold up everything else.
    let (name, bytes) = db::read_image_file(&path)?;
    Ok(session.with_vault(|v| v.store_image(&name, &bytes))?)
}

/// Format and size of the image an embed of `name` shows.
#[tauri::command(async)]
pub fn image_info(session: State<'_, Session>, name: String) -> Result<ImageInfo> {
    Ok(session.with_vault(|v| v.image_info(&name))?)
}

/// The bytes of the image named `name`, as a raw response.
#[tauri::command(async)]
pub fn read_image(session: State<'_, Session>, name: String) -> Result<Response> {
    Ok(Response::new(session.with_vault(|v| v.image_bytes(&name))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_survives_the_header() {
        assert_eq!(percent_decode("Pasted%20image%2020261210125831.png"), "Pasted image 20261210125831.png");
        assert_eq!(percent_decode("caf%C3%A9%20%F0%9F%93%B7.jpg"), "café 📷.jpg");
        assert_eq!(percent_decode("100%.png"), "100%.png");
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%zz%"), "%zz%");
        assert_eq!(percent_decode("%+1%-1"), "%+1%-1");
        assert_eq!(percent_decode(""), "");
    }
}
