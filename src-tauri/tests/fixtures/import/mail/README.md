# Mail, web archive and ANSI fixtures

Made for `tests/import_documents.rs`. All were generated for this repository.

| File | Written by | Holds |
|---|---|---|
| `00012.eml`, `Ferry times.eml` | Python `email` (the same message twice) | a text and an HTML body, a PDF and a PNG attachment |
| `post.nws` | Python `email` | a news post, Latin-1 text, quoted-printable |
| `harbour.mht` | Python `email`, with the headers Internet Explorer wrote | a page (Windows-1252, quoted-printable) and its picture |
| `welcome.ans` | by hand | a boxed screen in code page 437 with colour and cursor sequences, and a SAUCE record |
| `menu.txt` | by hand | text with colour sequences behind a `.txt` name |
