# Fixtures for salvaged documents

For `tests/import_salvage.rs` and the unit tests of `src/import/salvage.rs`: documents
in formats Hush has no reader for, and files that only carry such a document's name.

| File | What it is | Where it comes from |
|---|---|---|
| `tika-wordperfect50.wpd` | WordPerfect 5.0 | Apache Tika, `testWordPerfect_5_0.wp` |
| `tika-wordperfect51.wpd` | WordPerfect 5.1 | Apache Tika, `testWordPerfect_5_1.wp` |
| `tika-wordperfect6.wpd` | WordPerfect 6 or later | Apache Tika, `testWordPerfect.wpd` |
| `poi-word2.doc` | Word 2 for Windows | Apache POI, `word2.doc` |
| `harbour-office.wri` | Windows Write | written by hand (a script) after the format's description; LibreOffice 24.2 opens it and gives the same text |
| `harbour-office-word97.doc` | Word 97 | LibreOffice 24.2 Writer, from the same text |
| `harbour-office.wps` | stands in for a Works 2000 file | `harbour-office-word97.doc` with its `WordDocument` stream renamed to `CONTENTS`: an OLE file with UTF-16 text in a stream the Word reader does not take. Not written by Works |
| `picture.wps` | the start of a JPEG, then English sentences and noise | made for the test |
| `program.wps` | the start of a DOS/Windows program, then the same | made for the test |
| `archive.wps` | a zip with a text file | made for the test |
| `book.lit` | the signature of a Microsoft Reader book and noise | made for the test |

The `tika-*` files are test documents of the Apache Tika project
(<https://github.com/apache/tika>, module `tika-parser-miscoffice-module`, taken
2026-12-12), and `poi-word2.doc` is test data of the Apache POI project
(<https://github.com/apache/poi>, folder `test-data/document`, taken 2026-12-12).
They are copied unchanged apart from their names. Both projects are licensed under the
Apache License, Version 2.0 (<https://www.apache.org/licenses/LICENSE-2.0>). They are
used by tests only and are not part of the Hush application.

There is no real Works file and no real Write file among these: none was to be had
under a licence that allows it.
