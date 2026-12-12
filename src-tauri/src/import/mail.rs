//! Mail and news messages (`.eml`, `.nws`) and web archives (`.mht`): MIME files, read
//! with the `mail-parser` crate. The note is the body, the HTML part through the HTML
//! converter when there is one, else the text part, with the subject, sender and date
//! from the headers. Attachments are dropped; their names are listed at the end.

use mail_parser::{MessageParser, MessagePart, MimeHeaders, PartType};

use super::clean;
use super::document::Document;

/// Converts a MIME file. `None` when it has no header a message starts with: such a
/// file is imported as the text it is, as before. `web_archive` is an `.mht` file:
/// its other parts are the pictures and styles of the page, not attachments.
pub fn convert(bytes: &[u8], web_archive: bool) -> Option<Result<Document, String>> {
    let message = MessageParser::default().parse(bytes)?;
    let headers_found = message.subject().is_some() || message.from().is_some() || message.date().is_some();
    if !headers_found && message.content_type().is_none() {
        return None;
    }
    let mut warnings = Vec::new();
    // The parts the message shows as its body: the HTML one when there is one.
    let html = message.html_bodies().find_map(|p| match &p.body {
        PartType::Html(html) => Some(html.as_ref()),
        _ => None,
    });
    let markdown = match html {
        Some(html) => {
            let (markdown, dropped) = clean::html_document(html);
            warnings.extend(dropped);
            markdown
        }
        None => message
            .text_bodies()
            .find_map(|p| match &p.body {
                PartType::Text(text) => Some(text.replace("\r\n", "\n")),
                _ => None,
            })
            .unwrap_or_default(),
    };
    let (mut markdown, cleaned) = clean::clean(&markdown);
    warnings.extend(cleaned);

    let attachments: Vec<String> = if web_archive { Vec::new() } else { message.attachments().map(attachment_name).collect() };
    if markdown.trim().is_empty() && attachments.is_empty() {
        return Some(Err("no text in the message".into()));
    }
    if !attachments.is_empty() {
        if !markdown.is_empty() {
            markdown.push('\n');
        }
        markdown.push_str("**Attachments (not imported):** ");
        markdown.push_str(&attachments.iter().map(|a| super::document::escape(a)).collect::<Vec<_>>().join(", "));
        markdown.push('\n');
    }

    let mut fields = Vec::new();
    let subject = message.subject().map(one_line).filter(|s| !s.is_empty());
    if let Some(subject) = subject.as_ref().filter(|_| !web_archive) {
        fields.push(("subject", subject.clone()));
    }
    // A web archive's sender is the browser that saved it.
    if let Some(sender) = message.from().and_then(|from| from.first()).filter(|_| !web_archive) {
        let address = sender.address().map(one_line).filter(|a| !a.is_empty());
        let name = sender.name().map(one_line).filter(|n| !n.is_empty()).or_else(|| address.clone());
        if let Some(name) = name {
            fields.push(("author", name));
        }
        if let Some(address) = address {
            fields.push((super::AUTHOR_EMAIL_KEY, address));
        }
    }
    let created_at = message
        .date()
        .filter(|d| d.is_valid())
        .map(|d| d.to_timestamp() * 1000)
        // 1980-01-01: an earlier date is an unset clock.
        .filter(|&ms| ms >= 315_532_800_000 && ms <= crate::db::now_ms());
    Some(Ok(Document { markdown, created_at, warnings, title: subject, fields }))
}

fn attachment_name(part: &MessagePart<'_>) -> String {
    match part.attachment_name().map(one_line).filter(|n| !n.is_empty()) {
        Some(name) => name,
        None if part.is_message() => "a forwarded message".into(),
        None => "a file without a name".into(),
    }
}

/// A header value on one line, without control characters.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect()
}

/// Whether a file name is a number or a stock name, so that the subject makes the
/// better title: `00012`, `3fa9c2`, `message`, `msg-12`.
pub fn says_nothing(stem: &str) -> bool {
    let letters: String = stem.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect();
    let has_digit = stem.chars().any(|c| c.is_ascii_digit());
    letters.is_empty()
        || (has_digit && letters.chars().all(|c| ('a'..='f').contains(&c)))
        || matches!(letters.as_str(), "msg" | "message" | "mail" | "email" | "noname" | "untitled" | "unknown")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converted(mail: &str) -> Document {
        convert(mail.replace('\n', "\r\n").as_bytes(), false).expect("a message").expect("readable")
    }

    #[test]
    fn a_plain_message_keeps_its_headers_and_text() {
        let d = converted(
            "From: Jan de Vries <jan@example.org>\nTo: piet@example.org\nSubject: =?ISO-8859-1?Q?Caf=E9_times?=\n\
             Date: Mon, 12 Mar 2004 10:15:00 +0100\nContent-Type: text/plain; charset=ISO-8859-1\n\
             Content-Transfer-Encoding: quoted-printable\n\nThe caf=E9 opens at seven.\n",
        );
        assert_eq!(d.markdown, "The café opens at seven.\n");
        assert_eq!(d.title.as_deref(), Some("Café times"));
        assert_eq!(
            d.fields,
            [("subject", "Café times".to_string()), ("author", "Jan de Vries".into()), ("author_email", "jan@example.org".into())]
        );
        assert_eq!(chrono::DateTime::from_timestamp_millis(d.created_at.unwrap()).unwrap().to_rfc3339(), "2004-03-12T09:15:00+00:00");
    }

    #[test]
    fn the_html_part_wins_and_attachments_are_named() {
        let d = converted(
            "From: jan@example.org\nSubject: Ferry\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b1\"\n\n\
             --b1\nContent-Type: multipart/alternative; boundary=\"b2\"\n\n\
             --b2\nContent-Type: text/plain\n\nplain version\n\
             --b2\nContent-Type: text/html\n\n<html><body><h1>Ferry</h1><p>The <b>html</b> version</p></body></html>\n--b2--\n\
             --b1\nContent-Type: application/pdf; name=\"time_table.pdf\"\nContent-Disposition: attachment; filename=\"time_table.pdf\"\n\
             Content-Transfer-Encoding: base64\n\nJVBERi0xLjQK\n--b1--\n",
        );
        assert_eq!(d.markdown, "# Ferry\n\nThe **html** version\n\n**Attachments (not imported):** time_table.pdf\n");
        assert_eq!(d.fields[1], ("author", "jan@example.org".to_string()), "no name: the address");
    }

    #[test]
    fn text_without_headers_is_not_a_message() {
        assert!(convert(b"Just a note.\r\nNothing more.\r\n", false).is_none());
        assert!(convert(b"", false).is_none());
    }

    #[test]
    fn stock_file_names_say_nothing() {
        for stem in ["00012", "3fa9c2", "message", "msg-12", "Mail (3)", "", "1"] {
            assert!(says_nothing(stem), "{stem}");
        }
        for stem in ["Re_ ferry times", "ferry", "café", "abc", "2004 report"] {
            assert!(!says_nothing(stem), "{stem}");
        }
    }
}
