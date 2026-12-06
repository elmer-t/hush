//! Files a custom theme brings along (#262). The page's policy loads nothing from the
//! internet and nothing from disk, but it does allow `data:` images and fonts. So a
//! theme's fonts and images lie in the themes folder, the theme names them with a
//! relative `url(…)`, and [`embed`] puts each one into the text as a `data:` URL before
//! the page gets it. Nobody has to encode a font by hand.
//!
//! Only a relative path to a file inside the themes folder with a known extension is
//! embedded. Everything else stays as written, and the policy then decides: a remote URL
//! is not loaded.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The file types a theme can bring, by extension, with the type the page is told.
const TYPES: [(&str, &str); 10] = [
    ("woff2", "font/woff2"),
    ("woff", "font/woff"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
    ("svg", "image/svg+xml"),
];

/// The text would pass the cap with its files embedded, or one file alone is over it.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct TooLarge;

/// `css` with every relative `url(…)` that names a file of a known type inside `dir`
/// replaced by that file as a `data:` URL. `max` caps the length of the result.
///
/// Comments and strings outside `url(…)` are not touched (`@import "x.css"` stays; the
/// policy does not load it). A value with a backslash escape is left as written: a
/// name is read as it stands or not at all.
pub fn embed(css: &str, dir: &Path, max: u64) -> Result<String, TooLarge> {
    let real_dir = fs::canonicalize(dir).ok();
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut encoded: HashMap<PathBuf, Option<String>> = HashMap::new();
    // Everything before `copied` is in `out`.
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = comment_end(bytes, i),
            b'"' | b'\'' => i = string_end(bytes, i),
            b'u' | b'U' if opens_url(bytes, i) => {
                let Some(found) = url_value(css, i + 4) else {
                    i += 4;
                    continue;
                };
                if let Some((path, fragment)) = real_dir.as_deref().and_then(|dir| local_file(dir, found.value)) {
                    if !encoded.contains_key(&path) {
                        let url = data_url(&path, max)?;
                        encoded.insert(path.clone(), url);
                    }
                    if let Some(url) = &encoded[&path] {
                        out.push_str(&css[copied..i]);
                        out.push_str(&format!("url(\"{url}{fragment}\")"));
                        copied = found.end;
                        if out.len() as u64 > max {
                            return Err(TooLarge);
                        }
                    }
                }
                i = found.end;
            }
            _ => i += 1,
        }
    }
    out.push_str(&css[copied..]);
    if out.len() as u64 > max {
        return Err(TooLarge);
    }
    Ok(out)
}

/// The index after the comment that opens at `start`; the end of the text if it never closes.
fn comment_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    while i + 1 < bytes.len() {
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}

/// The index after the string that opens at `start`. A string ends at its quote, at a
/// line break (CSS calls that a bad string) or with the text.
fn string_end(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\n' => return i,
            b if b == quote => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Whether `url(` opens at `i`, as a function name of its own and not the tail of a
/// longer name (`my-url(`).
fn opens_url(bytes: &[u8], i: usize) -> bool {
    let name_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'\\' || b >= 0x80;
    bytes.len() >= i + 4 && bytes[i..i + 3].eq_ignore_ascii_case(b"url") && bytes[i + 3] == b'(' && (i == 0 || !name_byte(bytes[i - 1]))
}

struct UrlValue<'a> {
    value: &'a str,
    /// The index after the closing parenthesis.
    end: usize,
}

/// The value of the `url(` whose content starts at `start`, quoted or not; `None` when
/// it is not closed properly or holds a backslash.
fn url_value(css: &str, start: usize) -> Option<UrlValue<'_>> {
    let bytes = css.as_bytes();
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c);
    let mut i = start;
    while i < bytes.len() && space(bytes[i]) {
        i += 1;
    }
    let (from, to);
    match bytes.get(i)? {
        quote @ (b'"' | b'\'') => {
            from = i + 1;
            let close = bytes[from..].iter().position(|b| b == quote || *b == b'\n' || *b == b'\\')?;
            to = from + close;
            if bytes[to] != *quote {
                return None;
            }
            i = to + 1;
        }
        _ => {
            from = i;
            let close = bytes[from..].iter().position(|b| matches!(b, b')' | b'"' | b'\'' | b'(' | b'\\') || space(*b))?;
            to = from + close;
            if !(bytes[to] == b')' || space(bytes[to])) {
                return None;
            }
            i = to;
        }
    }
    while i < bytes.len() && space(bytes[i]) {
        i += 1;
    }
    (bytes.get(i) == Some(&b')')).then(|| UrlValue { value: &css[from..to], end: i + 1 })
}

/// The real path of the file `value` names inside `dir` (itself a real path), and the
/// `#fragment` that followed the name. `None` for anything that is not a relative path
/// of plain names to a file inside `dir`.
fn local_file<'a>(dir: &Path, value: &'a str) -> Option<(PathBuf, &'a str)> {
    let (path, fragment) = match value.find('#') {
        Some(at) => value.split_at(at),
        None => (value, ""),
    };
    // A scheme, a host, an absolute path, a query or an encoded name: not a plain file name.
    if path.is_empty() || path.starts_with('/') || path.chars().any(|c| matches!(c, ':' | '\\' | '?' | '%' | '\0') || c.is_control()) {
        return None;
    }
    let mut full = dir.to_path_buf();
    for part in path.split('/') {
        // `./wave.png` is the same file as `wave.png`; `..` and hidden names are not taken.
        if part == "." {
            continue;
        }
        if part.is_empty() || part.starts_with('.') || part.ends_with([' ', '.']) {
            return None;
        }
        full.push(part);
    }
    let real = fs::canonicalize(&full).ok()?;
    // A link may not lead out of the folder.
    (real.starts_with(dir) && real.is_file()).then_some((real, fragment))
}

/// The file at `path` as a `data:` URL; `None` for an unknown extension or a file that
/// cannot be read. A file that alone is over `max` is an error, so the user hears of it.
fn data_url(path: &Path, max: u64) -> Result<Option<String>, TooLarge> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let Some((_, mime)) = TYPES.iter().find(|(known, _)| *known == extension) else { return Ok(None) };
    let Ok(file) = fs::File::open(path) else { return Ok(None) };
    let mut bytes = Vec::new();
    // One byte past the cap is enough to know it is too large.
    if io::Read::read_to_end(&mut io::Read::take(file, max + 1), &mut bytes).is_err() {
        return Ok(None);
    }
    if bytes.len() as u64 > max {
        return Err(TooLarge);
    }
    Ok(Some(format!("data:{mime};base64,{}", base64(&bytes))))
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u64 = 1024 * 1024;

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("themes");
        fs::create_dir_all(dir.join("ocean")).unwrap();
        fs::write(dir.join("ocean/wave.png"), b"PNG!").unwrap();
        fs::write(dir.join("ocean/Plex.WOFF2"), b"font").unwrap();
        fs::write(dir.join("dot.svg"), b"<svg/>").unwrap();
        (root, dir)
    }

    #[test]
    fn base64_matches_the_standard() {
        for (text, expected) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(text.as_bytes()), expected);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
    }

    #[test]
    fn a_relative_url_to_a_file_in_the_folder_becomes_a_data_url() {
        let (_root, dir) = folder();
        let css = "a { background: url(ocean/wave.png) } @font-face { src: url( \"ocean/Plex.WOFF2\" ) format('woff2') } b { mask: URL('dot.svg#a') }";
        assert_eq!(
            embed(css, &dir, MAX).unwrap(),
            "a { background: url(\"data:image/png;base64,UE5HIQ==\") } @font-face { src: url(\"data:font/woff2;base64,Zm9udA==\") format('woff2') } \
             b { mask: url(\"data:image/svg+xml;base64,PHN2Zy8+#a\") }"
        );
    }

    #[test]
    fn a_leading_dot_slash_names_the_same_file() {
        let (_root, dir) = folder();
        assert_eq!(embed("a { background: url(./ocean/./wave.png) }", &dir, MAX).unwrap(), "a { background: url(\"data:image/png;base64,UE5HIQ==\") }");
    }

    #[test]
    fn what_is_not_a_plain_file_in_the_folder_stays_as_written() {
        let (root, dir) = folder();
        fs::write(root.path().join("config.json"), b"{}").unwrap();
        fs::write(dir.join("notes.txt"), b"text").unwrap();
        fs::write(dir.join(".hidden.png"), b"x").unwrap();
        for value in [
            "https://example.com/a.png",
            "//example.com/a.png",
            "http://example.com/a.woff2",
            "data:image/png;base64,AAAA",
            "../config.json",
            "ocean/../../config.json",
            "/etc/passwd",
            "C:/Windows/win.ini",
            "ocean\\wave.png",
            "ocean/wave.png?v=2",
            "ocean/wave%2Epng",
            "ocean//wave.png",
            "ocean/./../../config.json",
            ".hidden.png",
            "notes.txt",
            "ocean",
            "missing.png",
            "#fragment",
            "",
        ] {
            for css in [format!("a {{ background: url({value}) }}"), format!("a {{ background: url(\"{value}\") }}")] {
                assert_eq!(embed(&css, &dir, MAX).unwrap(), css, "{value}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folder_is_not_embedded() {
        let (root, dir) = folder();
        fs::write(root.path().join("secret.png"), b"secret").unwrap();
        std::os::unix::fs::symlink(root.path().join("secret.png"), dir.join("link.png")).unwrap();
        std::os::unix::fs::symlink(root.path(), dir.join("up")).unwrap();
        // A link that stays inside the folder is a file like any other.
        std::os::unix::fs::symlink(dir.join("ocean/wave.png"), dir.join("same.png")).unwrap();
        let css = "a { background: url(link.png), url(up/secret.png), url(same.png) }";
        assert_eq!(embed(css, &dir, MAX).unwrap(), "a { background: url(link.png), url(up/secret.png), url(\"data:image/png;base64,UE5HIQ==\") }");
    }

    #[test]
    fn comments_strings_and_other_functions_are_not_read_as_urls() {
        let (_root, dir) = folder();
        for css in [
            "/* url(ocean/wave.png) */ a { color: red }",
            "a::before { content: \"url(ocean/wave.png)\" }",
            "a::before { content: 'it\\'s url(ocean/wave.png)' }",
            "@import \"ocean/wave.png\";",
            "a { background: my-url(ocean/wave.png) }",
            "a { background: url(ocean/wave.png }",
            "a { background: url(ocean/wave.png extra) }",
            "a { background: url(ocean/wa\\76 e.png) }",
            "a { background: url(\"ocean/wave.png) }\nb { color: red }",
            "/* never closed url(ocean/wave.png)",
            "url(",
            "a { background: image-set(\"ocean/wave.png\" 1x) }",
        ] {
            assert_eq!(embed(css, &dir, MAX).unwrap(), css, "{css}");
        }
        // After a comment and a string, a real one is still found.
        assert_eq!(
            embed("/* x */ a { content: \")\"; background: url(ocean/wave.png) }", &dir, MAX).unwrap(),
            "/* x */ a { content: \")\"; background: url(\"data:image/png;base64,UE5HIQ==\") }"
        );
    }

    #[test]
    fn text_other_than_ascii_passes_untouched() {
        let (_root, dir) = folder();
        fs::write(dir.join("zee.png"), b"PNG!").unwrap();
        let css = "a::after { content: \"→ café\" } /* überschrift */ b { background: url(zee.png) } c { font-family: \"Ünï\" }";
        assert_eq!(
            embed(css, &dir, MAX).unwrap(),
            "a::after { content: \"→ café\" } /* überschrift */ b { background: url(\"data:image/png;base64,UE5HIQ==\") } c { font-family: \"Ünï\" }"
        );
    }

    #[test]
    fn the_cap_holds_for_the_text_after_embedding() {
        let (_root, dir) = folder();
        fs::write(dir.join("big.png"), vec![0u8; 600]).unwrap();
        // 600 bytes are 800 in base64: once fits under 1000, twice does not.
        assert!(embed("a { background: url(big.png) }", &dir, 1000).is_ok());
        assert_eq!(embed("a { background: url(big.png) } b { background: url(big.png) }", &dir, 1000), Err(TooLarge));
        // A file that alone is over the cap.
        assert_eq!(embed("a { background: url(big.png) }", &dir, 500), Err(TooLarge));
        // A file of a type that is not embedded does not count, whatever its size.
        fs::write(dir.join("big.txt"), vec![0u8; 600]).unwrap();
        assert!(embed("a { background: url(big.txt) }", &dir, 500).is_ok());
        // Text that is over the cap without any file.
        assert_eq!(embed(&"a".repeat(1001), &dir, 1000), Err(TooLarge));
    }

    #[test]
    fn a_folder_that_is_not_there_embeds_nothing() {
        let css = "a { background: url(ocean/wave.png) }";
        assert_eq!(embed(css, Path::new("/nonexistent/themes"), MAX).unwrap(), css);
    }
}
