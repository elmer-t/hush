//! Images stored in the vault (#323): the bytes of a pasted, dropped or chosen picture,
//! under a name a note embeds as `![[name.png]]`. See docs/decisions.md, Images.

use std::io::Read;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::{Error, Result, Vault, now_ms};
use crate::image::{self, Format, MAX_IMAGE_BYTES};

/// What storing an image answers: the name to embed, which is the wanted name cleaned,
/// numbered when it was taken, or the name the same bytes were stored under before.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StoredImage {
    pub name: String,
}

/// An image without its bytes: what the editor needs to make room for it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ImageInfo {
    pub name: String,
    pub format: Format,
    /// In pixels as shown; `None` when the header could not be read.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Replaces the image rows of note `id` with `names` ([`image::name_key`] form).
pub(super) fn set_note_images(conn: &Connection, id: i64, names: &[String]) -> Result<()> {
    conn.prepare_cached("DELETE FROM note_images WHERE note_id = ?1")?.execute([id])?;
    let mut insert = conn.prepare_cached("INSERT OR IGNORE INTO note_images(note_id, name_key) VALUES (?1, ?2)")?;
    for name in names {
        insert.execute(params![id, name])?;
    }
    Ok(())
}

/// The file name and the bytes of the image file at `path`, for [`Vault::store_image`].
/// At most one byte over the cap is read, whatever the file system says the size is (a
/// device or a pipe has none), and the caller reads before it takes the vault.
pub fn read_image_file(path: &Path) -> Result<(String, Vec<u8>)> {
    let file = std::fs::File::open(path).map_err(Error::ImageFile)?;
    if file.metadata().map_err(Error::ImageFile)?.len() > MAX_IMAGE_BYTES {
        return Err(Error::ImageTooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes).map_err(Error::ImageFile)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(Error::ImageTooLarge);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((name, bytes))
}

/// The images no note names, trashed notes included. Reads `images` and `note_images`
/// only, never `notes`.
const UNUSED: &str = "SELECT id FROM images WHERE NOT EXISTS (SELECT 1 FROM note_images n WHERE n.name_key = images.name_key)";

impl Vault {
    /// Stores `bytes` as an image named after `wanted` and returns the name it got.
    /// The same bytes are stored once: a second time answers with the first name,
    /// whatever name was asked for.
    pub fn store_image(&mut self, wanted: &str, bytes: &[u8]) -> Result<StoredImage> {
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(Error::ImageTooLarge);
        }
        let format = Format::of(bytes).ok_or(Error::UnsupportedImage)?;
        let hash = Sha256::digest(bytes);
        let tx = self.conn.transaction()?;
        let stored: Option<String> =
            tx.query_row("SELECT name FROM images WHERE sha256 = ?1", [hash.as_slice()], |r| r.get(0)).optional()?;
        if let Some(name) = stored {
            return Ok(StoredImage { name });
        }
        let name = free_name(&tx, &image::clean_name(wanted, format))?;
        let (width, height) = image::dimensions(format, bytes).unzip();
        tx.execute(
            "INSERT INTO images(name, name_key, sha256, format, bytes, width, height, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![name, image::name_key(&name), hash.as_slice(), format.as_str(), bytes.len() as i64, width, height, now_ms()],
        )?;
        tx.execute("INSERT INTO image_data(image_id, data) VALUES (?1, ?2)", params![tx.last_insert_rowid(), bytes])?;
        tx.commit()?;
        Ok(StoredImage { name })
    }

    /// The image an embed of `name` shows (case ignored), without its bytes.
    pub fn image_info(&self, name: &str) -> Result<ImageInfo> {
        self.conn
            .query_row(
                "SELECT name, format, width, height FROM images WHERE name_key = ?1",
                [image::name_key(name)],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
            .and_then(|(name, format, width, height)| Some(ImageInfo { name, format: Format::from_stored(&format)?, width, height }))
            .ok_or(Error::ImageNotFound)
    }

    /// The bytes of the image named `name` (case ignored), as they were stored.
    pub fn image_bytes(&self, name: &str) -> Result<Vec<u8>> {
        self.conn
            .query_row(
                "SELECT d.data FROM images i JOIN image_data d ON d.image_id = i.id WHERE i.name_key = ?1",
                [image::name_key(name)],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::ImageNotFound)
    }

    /// Removes every image that no note names any more, with its bytes. Returns how
    /// many. Run at unlock and not at save: after a save that removed an embed, undo
    /// can still bring the embed back. `secure_delete` overwrites the bytes, so the time
    /// grows with what is removed.
    pub fn remove_unused_images(&mut self) -> Result<usize> {
        // Only deletes: the free pages go back after unlock, by the free-space job (#305).
        Ok(self.conn.execute(&format!("DELETE FROM images WHERE id IN ({UNUSED})"), [])?)
    }
}

/// `name`, or `name` with the first number from 2 that makes it free.
fn free_name(conn: &Connection, name: &str) -> Result<String> {
    let mut taken = conn.prepare_cached("SELECT 1 FROM images WHERE name_key = ?1")?;
    let mut candidate = name.to_string();
    let mut n = 1;
    while taken.exists([image::name_key(&candidate)])? {
        n += 1;
        candidate = image::numbered_name(name, n);
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::samples::{GIF, JPEG, PNG, WEBP};

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(&dir.path().join("v.hush"), "test passphrase").unwrap();
        (dir, vault)
    }

    fn count(vault: &Vault, sql: &str) -> i64 {
        vault.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// The names note `id` embeds, as stored.
    fn embedded(vault: &Vault, id: i64) -> Vec<String> {
        let mut stmt = vault.conn.prepare("SELECT name_key FROM note_images WHERE note_id = ?1 ORDER BY name_key").unwrap();
        stmt.query_map([id], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    }

    /// Different bytes that are still a PNG: the sample with something after its end.
    fn other_png(tail: u8) -> Vec<u8> {
        [PNG, &[tail]].concat()
    }

    #[test]
    fn each_format_is_stored_and_read_back_byte_for_byte() {
        let (_dir, mut vault) = vault();
        for (wanted, bytes, format) in
            [("a.png", PNG, Format::Png), ("b.gif", GIF, Format::Gif), ("c.webp", WEBP, Format::Webp), ("d.jpg", JPEG, Format::Jpeg)]
        {
            let stored = vault.store_image(wanted, bytes).unwrap();
            assert_eq!(stored.name, wanted);
            assert_eq!(vault.image_bytes(wanted).unwrap(), bytes);
            let info = vault.image_info(wanted).unwrap();
            assert_eq!((info.format, info.width, info.height), (format, Some(3), Some(2)));
        }
    }

    #[test]
    fn a_file_that_is_no_image_is_refused_whatever_its_name() {
        let (_dir, mut vault) = vault();
        for bytes in [&b"%PDF-1.7\n%..."[..], b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", b"BM\x46\0\0\0\0\0\0\0"] {
            assert!(matches!(vault.store_image("picture.png", bytes), Err(Error::UnsupportedImage)));
        }
        assert_eq!(count(&vault, "SELECT count(*) FROM images"), 0);
    }

    #[test]
    fn an_image_over_the_cap_is_refused() {
        let (_dir, mut vault) = vault();
        let mut big = PNG.to_vec();
        big.resize(MAX_IMAGE_BYTES as usize + 1, 0);
        assert!(matches!(vault.store_image("big.png", &big), Err(Error::ImageTooLarge)));
        big.truncate(MAX_IMAGE_BYTES as usize);
        assert_eq!(vault.store_image("big.png", &big).unwrap().name, "big.png");
    }

    /// A sparse file far over the cap: were it read, the test would need that memory.
    #[test]
    fn a_file_over_the_cap_is_refused_without_being_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.png");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(1 << 40).unwrap();
        assert!(matches!(read_image_file(&path), Err(Error::ImageTooLarge)));
    }

    /// A device has no size, and no end: reading stops one byte over the cap.
    #[cfg(unix)]
    #[test]
    fn a_file_without_a_size_is_read_no_further_than_the_cap() {
        assert!(matches!(read_image_file(Path::new("/dev/zero")), Err(Error::ImageTooLarge)));
    }

    #[test]
    fn a_file_is_stored_under_its_file_name() {
        let (dir, mut vault) = vault();
        let path = dir.path().join("Holiday photo.PNG");
        std::fs::write(&path, PNG).unwrap();
        let (name, bytes) = read_image_file(&path).unwrap();
        assert_eq!(vault.store_image(&name, &bytes).unwrap().name, "Holiday photo.PNG");
        assert!(matches!(read_image_file(&dir.path().join("missing.png")), Err(Error::ImageFile(_))));
    }

    #[test]
    fn the_same_bytes_are_stored_once_under_the_first_name() {
        let (_dir, mut vault) = vault();
        assert_eq!(vault.store_image("first.png", PNG).unwrap().name, "first.png");
        assert_eq!(vault.store_image("second.png", PNG).unwrap().name, "first.png");
        assert_eq!(count(&vault, "SELECT count(*) FROM images"), 1);
        assert_eq!(count(&vault, "SELECT count(*) FROM image_data"), 1);
    }

    #[test]
    fn a_taken_name_gets_a_number_also_in_another_case() {
        let (_dir, mut vault) = vault();
        assert_eq!(vault.store_image("a.png", PNG).unwrap().name, "a.png");
        assert_eq!(vault.store_image("A.PNG", &other_png(1)).unwrap().name, "A 2.PNG");
        assert_eq!(vault.store_image("a.png", &other_png(2)).unwrap().name, "a 3.png");
        // Found under any case.
        assert_eq!(vault.image_info("A.png").unwrap().name, "a.png");
        assert_eq!(vault.image_bytes("a 2.png").unwrap(), other_png(1));
    }

    #[test]
    fn the_name_is_cleaned_and_gets_the_extension_of_the_real_format() {
        let (_dir, mut vault) = vault();
        assert_eq!(vault.store_image("C:\\tmp\\a[1]|b#c.jpg", PNG).unwrap().name, "a1bc.png");
    }

    #[test]
    fn a_missing_image_is_not_found() {
        let (_dir, vault) = vault();
        assert!(matches!(vault.image_info("none.png"), Err(Error::ImageNotFound)));
        assert!(matches!(vault.image_bytes("none.png"), Err(Error::ImageNotFound)));
    }

    #[test]
    fn saving_a_body_writes_the_images_it_embeds() {
        let (_dir, mut vault) = vault();
        let id = vault.create_note("", "Note", "![[a.png]] and ![[B.gif]]").unwrap();
        assert_eq!(embedded(&vault, id), ["a.png", "b.gif"]);
        vault.update_body(id, "![[a.png]]").unwrap();
        assert_eq!(embedded(&vault, id), ["a.png"]);
    }

    #[test]
    fn only_image_embeds_count() {
        let (_dir, mut vault) = vault();
        let id = vault.create_note("", "Note", "![[Note]] ![[file.pdf]] ![[dir/a.png|300]] ![[A.PNG]] [[b.png]]").unwrap();
        assert_eq!(embedded(&vault, id), ["a.png"]);
    }

    /// Rather an image too many than one too few: this parser and the Live editor do
    /// not agree on every fence, and an image the note shows must never be removed.
    #[test]
    fn an_embed_in_code_or_frontmatter_keeps_its_image_too() {
        let (_dir, mut vault) = vault();
        let body = "---\ncover: \"![[front.png]]\"\n---\n`![[inline.png]]`\n\n```\n![[fenced.png]]\n```\n";
        let id = vault.create_note("", "Note", body).unwrap();
        assert_eq!(embedded(&vault, id), ["fenced.png", "front.png", "inline.png"]);
        // Fences the two parsers read differently: a longer fence holding a shorter one,
        // and a line of inline code that starts with three backticks.
        for body in ["````\n```\n````\n![[shown.png]]", "```x``` is inline\n\n![[shown.png]]"] {
            vault.update_body(id, body).unwrap();
            assert_eq!(embedded(&vault, id), ["shown.png"], "{body}");
        }
    }

    #[test]
    fn an_image_embed_is_not_a_link() {
        let (_dir, mut vault) = vault();
        vault.create_note("", "Note", "![[a.png]] ![[Other]] [[Real]]").unwrap();
        assert_eq!(count(&vault, "SELECT count(*) FROM links"), 1);
    }

    #[test]
    fn an_image_no_note_names_is_removed_at_the_next_cleanup_not_at_save() {
        let (_dir, mut vault) = vault();
        vault.store_image("a.png", PNG).unwrap();
        vault.store_image("b.gif", GIF).unwrap();
        let id = vault.create_note("", "Note", "![[a.png]] ![[b.gif]]").unwrap();
        vault.update_body(id, "![[a.png]]").unwrap();
        assert_eq!(vault.image_bytes("b.gif").unwrap(), GIF, "kept until the cleanup, for undo");
        assert_eq!(vault.remove_unused_images().unwrap(), 1);
        assert!(matches!(vault.image_bytes("b.gif"), Err(Error::ImageNotFound)));
        assert_eq!(count(&vault, "SELECT count(*) FROM image_data"), 1);
        assert_eq!(vault.image_bytes("a.png").unwrap(), PNG);
    }

    #[test]
    fn a_note_that_named_an_image_before_it_existed_keeps_it() {
        let (_dir, mut vault) = vault();
        vault.create_note("", "Old", "![[Diagram.png]]").unwrap();
        vault.store_image("diagram.png", PNG).unwrap();
        assert_eq!(vault.remove_unused_images().unwrap(), 0);
    }

    #[test]
    fn a_trashed_note_keeps_its_image_until_it_is_deleted_for_good() {
        let (_dir, mut vault) = vault();
        vault.store_image("a.png", PNG).unwrap();
        let id = vault.create_note("", "Note", "![[a.png]]").unwrap();
        vault.trash_note(id).unwrap();
        assert_eq!(embedded(&vault, id), ["a.png"]);
        assert_eq!(vault.remove_unused_images().unwrap(), 0);
        vault.restore_note(id).unwrap();
        assert_eq!(embedded(&vault, id), ["a.png"]);
        assert_eq!(vault.image_bytes("a.png").unwrap(), PNG);

        vault.trash_note(id).unwrap();
        vault.delete_note(id).unwrap();
        assert_eq!(count(&vault, "SELECT count(*) FROM note_images"), 0);
        assert_eq!(vault.remove_unused_images().unwrap(), 1);
    }

    #[test]
    fn a_trashed_folder_keeps_its_images() {
        let (_dir, mut vault) = vault();
        vault.store_image("a.png", PNG).unwrap();
        let id = vault.create_note("trip", "Note", "![[a.png]]").unwrap();
        vault.trash_folder("trip").unwrap();
        assert_eq!(embedded(&vault, id), ["a.png"]);
        assert_eq!(vault.remove_unused_images().unwrap(), 0);
    }

    /// Every way a note goes for good takes its rows along.
    #[test]
    fn deleting_notes_for_good_removes_their_image_rows() {
        let (_dir, mut vault) = vault();
        let rows = |v: &Vault| count(v, "SELECT count(*) FROM note_images");

        let id = vault.create_note("", "Emptied", "![[a.png]]").unwrap();
        vault.trash_note(id).unwrap();
        vault.empty_trash().unwrap();
        assert_eq!(rows(&vault), 0);

        vault.create_note("trip", "In folder", "![[a.png]]").unwrap();
        vault.trash_folder("trip").unwrap();
        let group: i64 = vault.conn.query_row("SELECT deleted_at FROM trash_folders", [], |r| r.get(0)).unwrap();
        vault.delete_trash_folder(group).unwrap();
        assert_eq!(rows(&vault), 0);

        let id = vault.create_note("", "Purged", "![[a.png]]").unwrap();
        vault.trash_note(id).unwrap();
        vault.backdate_trash(id, 365).unwrap();
        vault.purge_trash().unwrap();
        assert_eq!(rows(&vault), 0);
    }

    /// Elmer's vault holds about 800,000 notes: the cleanup may not read them.
    #[test]
    fn the_cleanup_does_not_scan_notes() {
        let (_dir, vault) = vault();
        let mut stmt = vault.conn.prepare(&format!("EXPLAIN QUERY PLAN DELETE FROM images WHERE id IN ({UNUSED})")).unwrap();
        let plan: Vec<String> = stmt.query_map([], |r| r.get(3)).unwrap().map(|r| r.unwrap()).collect();
        let plan = plan.join("\n");
        assert!(!plan.contains("notes"), "{plan}");
        assert!(plan.contains("note_images_name"), "{plan}");
    }
}
