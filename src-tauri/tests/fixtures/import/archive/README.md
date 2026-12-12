# Archive fixtures

Made for `tests/import_archives.rs`. All were generated for this repository.

| File | Written by | Holds |
|---|---|---|
| `harbour.zip` | Info-ZIP `zip -r` | a text file, nested folders with a Markdown file, a text file and a `.docx`, a saved web page with its `page_files` folder, a picture, an `.ini` file |
| `nested.zip` | Python `zipfile` | a note and `inner.zip`, which holds a note |
| `notes.txt.gz` | `gzip` | one text file |
| `locked.zip` | Info-ZIP `zip -e` (ZipCrypto) | one text file, password-protected |
| `bomb.zip` | Python `zipfile` | one text file of 43 MB in 105 kB |
| `traversal.zip` | Python `zipfile` | a note and an entry named `../../outside.txt` |
| `pictures.zip` | Python `zipfile` | two pictures, nothing to import |
