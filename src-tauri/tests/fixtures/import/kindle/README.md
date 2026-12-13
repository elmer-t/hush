# Kindle and Palm fixtures

Books for `tests/import_kindle.rs` and the unit tests of `src/import/mobi.rs`. All are made from `../epub/harbour-epub3.epub` with Calibre 7.6 (`ebook-convert`).

| File | Made with | What it holds |
|---|---|---|
| `harbour.mobi` | `--mobi-file-type old` | Mobipocket 6: one HTML file with page breaks, links by position, PalmDoc compression |
| `harbour.prc` | copy of `harbour.mobi` | the same book under the other extension |
| `harbour-both.mobi` | `--mobi-file-type both` | Mobipocket 6 and KF8 in one file, as Kindle tools write |
| `harbour.azw3` | output `.azw3` | KF8 only |
| `harbour-palmdoc.pdb` | `--format doc` | PalmDoc: compressed plain text |
| `harbour-ereader.pdb` | `--format ereader` | an eReader book, which is not read |
| `protected.mobi` | `harbour.mobi` with the encryption type set to 2 | a book that says it is protected |
| `symbols.pdb` | written by hand | the start of a Microsoft debug-symbols file |
