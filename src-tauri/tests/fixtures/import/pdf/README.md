# PDF fixtures

Made for `tests/import_documents.rs`. All were generated for this repository; none
comes from elsewhere.

| File | Written by | Holds |
|---|---|---|
| `report-libreoffice.pdf` | LibreOffice 24.2 Writer (PDF export) | two pages of wrapped paragraphs, a heading, page numbers |
| `two-columns.pdf` | ReportLab 4 (two frames on one A4 page) | a text that runs down the left column and on in the right one |
| `scanned.pdf` | Pillow (one greyscale picture as a page) | a picture of text, no text layer |
| `locked.pdf` | pypdf, AES-256, user password | `report-libreoffice.pdf`, needs a password to open |
| `locked-rc4.pdf` | pypdf, RC4 128 bit, user password | the same, in the older encryption |
| `print-only.pdf` | pypdf, AES-128, owner password only | the same; opens without a password |
