# Office fixtures

Made for `tests/import_documents.rs`. The `ferry-*` files hold the same short text ("Ferry notes").

| File | Written by |
|---|---|
| `ferry-pandoc.docx` | pandoc 3.1.3 from Markdown |
| `ferry-libreoffice.docx`, `ferry-libreoffice.odt` | LibreOffice 24.2 Writer, converted from the pandoc file |
| `ferry-word-template.docx` | python-docx 1.x: its parts (styles, numbering, settings) are those of a document saved by Word, the body is generated |
| `locked.docx` | the LibreOffice file encrypted with msoffcrypto-tool, password `secret` (the OLE wrapper Word writes) |
| `locked.odt` | LibreOffice 24.2 Writer, saved with password `secret` |
| `empty.docx` | by hand (Python zipfile): one paragraph with a drawing and no text |
| `empty-date.docx` | by hand (Python zipfile): one paragraph, no properties part |

No file here was saved by Microsoft Word itself.
