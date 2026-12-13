# Word .doc fixtures

Made for `tests/import_documents.rs`.

| File | Written by |
|---|---|
| `ferry-libreoffice.doc` | LibreOffice 24.2 Writer ("MS Word 97"), the same "Ferry notes" text as the office fixtures |
| `poi-simple.doc` | Word 97 SR-2 |
| `poi-SampleDoc.doc` | Word 2003 or 2007 in compatibility mode (two pages, a header) |
| `poi-HeaderFooterUnicode.doc` | Word 2003 (headers, footers, accented text, a euro sign) |
| `poi-Word95.doc` | Word 95 |
| `poi-Word6.doc` | Word 6 |
| `poi-PasswordProtected.doc` | Word, with a password to open |

The `poi-*` files are test data of the Apache POI project
(<https://github.com/apache/poi>, folder `test-data/document`, taken 2026-12-12),
copied unchanged apart from the `poi-` prefix. Apache POI is licensed under the
Apache License, Version 2.0 (<https://www.apache.org/licenses/LICENSE-2.0>).
They are used by tests only and are not part of the Hush application.
