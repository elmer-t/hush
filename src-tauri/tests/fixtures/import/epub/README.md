# EPUB fixtures

Books for `tests/import_books.rs` and the unit tests of `src/import/epub.rs` and `archive.rs`. The text was written for these fixtures.

| File | Made with | What it holds |
|---|---|---|
| `harbour-epub2.epub` | pandoc 3.1.3, `-t epub2 --split-level=1` | EPUB 2: title page, three chapters and a colophon; two authors, publisher, date, subjects; links between the chapters, a link to the web, an image; `toc.ncx` |
| `harbour-epub3.epub` | pandoc 3.1.3, `-t epub3 --split-level=1` | the same book as EPUB 3, with a navigation page |
| `lighthouse-handmade.epub` | Python `zipfile` | EPUB 2 written by hand: `opf:` prefixes in the package, `%20` in file names, a cover of one image, a nested table of contents with two entries for one file, a short notes page, a chapter file that is missing, links to a place in the same file, to an image and to a file that is not in the book |
| `protected.epub` | Python `zipfile` | `harbour-epub3.epub` with scrambled chapters and a `META-INF/encryption.xml` that lists one of them under AES |
