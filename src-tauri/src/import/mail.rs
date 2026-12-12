//! Mail and news messages (`.eml`, `.nws`) and web archives (`.mht`): MIME files, read
//! with the `mail-parser` crate. The note is the body, the HTML part through the HTML
//! converter when there is one, else the text part, with the subject, sender and date
//! from the headers. Attachments are dropped; their names are listed at the end.

use mail_parser::{MessageParser, MessagePart, MimeHeaders, PartType};

use super::clean;
use super::MAX_TEXT_BYTES;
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
    // What the message shows as its body, in order: usually one part, but a mailing
    // list footer or the text after an inline picture is a part of its own.
    let mut body: Vec<&PartType> = if web_archive {
        // The page: the first HTML part, wherever it is among the page's files.
        message.parts.iter().map(|p| &p.body).filter(|b| matches!(b, PartType::Html(_))).take(1).collect()
    } else {
        message.html_bodies().map(|p| &p.body).collect()
    };
    if !body.iter().any(|b| matches!(b, PartType::Html(_))) && !web_archive {
        body = message.text_bodies().map(|p| &p.body).collect();
    }
    let size: usize = body.iter().map(|b| if let PartType::Html(t) | PartType::Text(t) = b { t.len() } else { 0 }).sum();
    if size as u64 > MAX_TEXT_BYTES {
        // Before the converter builds a tree of it.
        return Some(Err(format!("too large to import as text ({:.1} MB)", size as f64 / 1_048_576.0)));
    }
    let mut warnings = Vec::new();
    let mut sections = Vec::new();
    for part in body {
        let (section, dropped) = match part {
            PartType::Html(html) => {
                let (markdown, mut dropped) = clean::html_document(html);
                let (markdown, more) = clean::clean(&markdown);
                dropped.extend(more);
                (markdown, dropped)
            }
            PartType::Text(text) => clean::clean(&text.replace("\r\n", "\n")),
            _ => continue,
        };
        for warning in dropped {
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
        if !section.trim().is_empty() {
            sections.push(section.trim_end().to_string());
        }
    }
    let mut markdown = sections.join("\n\n");
    if !markdown.is_empty() {
        markdown.push('\n');
    }

    // A picture the HTML shows in place (it has a content id) is part of the page.
    let attachments: Vec<String> = match web_archive {
        true => Vec::new(),
        false => message.attachments().filter(|p| p.content_id().is_none()).map(attachment_name).collect(),
    };
    if markdown.is_empty() && attachments.is_empty() {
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
    // The headers say who wrote the message and when; a rule that reads the first
    // lines of the text would find the headers of a quoted message instead.
    Some(Ok(Document { markdown, created_at, warnings, title: subject, fields, fields_win: !web_archive }))
}

fn attachment_name(part: &MessagePart<'_>) -> String {
    match part.attachment_name().map(one_line).filter(|n| !n.is_empty()) {
        Some(name) => name,
        None if part.is_message() => "a forwarded message".into(),
        None => "a file without a name".into(),
    }
}

/// A header value on one line, without control characters, cut at 200 characters.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().filter(|c| !c.is_control()).take(200).collect()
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
    fn every_body_part_is_kept_in_order() {
        let d = converted(
            "From: jan@example.org\nSubject: List\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b\"\n\n\
             --b\nContent-Type: text/plain\n\nThe message itself.\n\
             --b\nContent-Type: image/png\nContent-Disposition: inline\nContent-ID: <logo@x>\nContent-Transfer-Encoding: base64\n\niVBORw0KGgo=\n\
             --b\nContent-Type: text/html\n\n<p>The <i>footer</i> of the list.</p>\n--b--\n",
        );
        assert_eq!(d.markdown, "The message itself.\n\nThe *footer* of the list.\n", "and the inline picture is no attachment");
    }

    #[test]
    fn a_web_archive_is_its_first_html_part_wherever_it_is() {
        let archive = "From: <Saved by a browser>\nSubject: Page\nMIME-Version: 1.0\nContent-Type: multipart/related; boundary=\"b\"\n\n\
             --b\nContent-Type: text/css\nContent-Location: http://example.com/a.css\n\np { color: red }\n\
             --b\nContent-Type: text/html\nContent-Location: http://example.com/\n\n<h1>Page</h1><p>Text of the page.</p>\n--b--\n";
        let d = convert(archive.replace('\n', "\r\n").as_bytes(), true).unwrap().unwrap();
        assert_eq!(d.markdown, "# Page\n\nText of the page.\n");
        assert!(d.fields.is_empty() && !d.fields_win, "{:?}", d.fields);
    }

    #[test]
    fn a_long_subject_is_cut() {
        let d = converted(&format!("From: a@example.org\nSubject: {}\n\nText.\n", "word ".repeat(200)));
        assert_eq!(d.title.unwrap().chars().count(), 200);
    }
}
