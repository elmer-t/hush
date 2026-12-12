mod common;

use hush_lib::db::{DateField, Facets, NewNote, ReadFilter, ReadStatus, SearchQuery, Vault};
use hush_lib::markdown::parse_date;

fn titles(vault: &Vault, q: &SearchQuery) -> Vec<String> {
    vault.search(q).unwrap().into_iter().map(|h| h.note.title).collect()
}

fn text(t: &str) -> SearchQuery {
    SearchQuery { text: t.into(), ..Default::default() }
}

fn seeded() -> (tempfile::TempDir, Vault) {
    let (dir, mut vault) = common::vault();
    vault
        .create_note(
            "journal/2019",
            "Lighthouse",
            "---\nauthor: Ada\ntopic: Travel\ncreated: 2019-06-01\nmood: calm\n---\nWe walked to the café. #jr",
        )
        .unwrap();
    vault
        .create_note(
            "journal/2020",
            "Dream of the sea",
            "---\nauthor: Bob\ntopic: Dreams\ncreated: 2020-01-15\n---\nA lighthouse in the fog. #dr #jr/night",
        )
        .unwrap();
    vault.create_note("work", "Meeting", "---\ncreated: 2021-02-02\n---\nBudget review").unwrap();
    (dir, vault)
}

#[test]
fn text_search_ranks_title_matches_first_with_snippets() {
    let (_dir, vault) = seeded();
    let hits = vault.search(&text("lighthouse")).unwrap();
    assert_eq!(hits.iter().map(|h| h.note.title.as_str()).collect::<Vec<_>>(), vec!["Lighthouse", "Dream of the sea"]);
    assert_eq!(hits[0].snippet, None, "title-only match has no body snippet");
    let snippet = hits[1].snippet.as_deref().unwrap();
    assert!(snippet.contains("\u{2}lighthouse\u{3}"), "{snippet}");
}

#[test]
fn prefix_diacritics_and_syntax_safety() {
    let (_dir, vault) = seeded();
    assert_eq!(titles(&vault, &text("ligh")), vec!["Lighthouse", "Dream of the sea"]);
    assert_eq!(titles(&vault, &text("cafe")), vec!["Lighthouse"]);
    assert_eq!(titles(&vault, &text("budget AND")), Vec::<String>::new());
    assert!(vault.search(&text(r#"" ( * NEAR OR"#)).is_ok());
}

#[test]
fn empty_text_lists_newest_first() {
    let (_dir, vault) = seeded();
    assert_eq!(titles(&vault, &text("")), vec!["Meeting", "Dream of the sea", "Lighthouse"]);
}

#[test]
fn filters() {
    let (_dir, vault) = seeded();
    let q = |f: fn(&mut SearchQuery)| {
        let mut q = SearchQuery::default();
        f(&mut q);
        titles(&vault, &q)
    };
    assert_eq!(q(|q| q.tags = vec!["jr".into()]), vec!["Dream of the sea", "Lighthouse"]);
    assert_eq!(q(|q| q.tags = vec!["jr".into(), "dr".into()]), vec!["Dream of the sea"]);
    assert_eq!(q(|q| q.tags = vec!["JR".into()]), Vec::<String>::new(), "tags are case-sensitive");
    assert_eq!(q(|q| q.tags = vec!["Jr".into()]), Vec::<String>::new(), "also for nested tags");
    assert_eq!(q(|q| q.topic = Some("travel".into())), vec!["Lighthouse"]);
    assert_eq!(q(|q| q.author = Some("bob".into())), vec!["Dream of the sea"]);
    assert_eq!(q(|q| q.folder = Some("journal".into())), vec!["Dream of the sea", "Lighthouse"]);
    assert_eq!(q(|q| q.folder = Some("journal/2019/".into())), vec!["Lighthouse"]);
    assert_eq!(q(|q| q.attributes = vec![("Mood".into(), "CALM".into())]), vec!["Lighthouse"]);
    assert_eq!(
        q(|q| {
            q.from = parse_date("2020-01-01");
            q.to = parse_date("2021-01-01");
        }),
        vec!["Dream of the sea"]
    );
    assert_eq!(
        q(|q| {
            q.date_field = DateField::Updated;
            q.to = parse_date("2000-01-01");
        }),
        Vec::<String>::new()
    );
}

#[test]
fn text_and_filters_combine() {
    let (_dir, vault) = seeded();
    let q = SearchQuery { text: "lighthouse".into(), author: Some("Ada".into()), ..Default::default() };
    assert_eq!(titles(&vault, &q), vec!["Lighthouse"]);
}

#[test]
fn search_follows_edits_and_deletes() {
    let (_dir, mut vault) = seeded();
    let id = vault.search(&text("budget")).unwrap()[0].note.id;
    vault.update_body(id, "Forecast").unwrap();
    assert!(titles(&vault, &text("budget")).is_empty());
    assert_eq!(titles(&vault, &text("forecast")), vec!["Meeting"]);
    vault.rename_note(id, "work", "Planning").unwrap();
    assert_eq!(titles(&vault, &text("planning")), vec!["Planning"]);
    vault.delete_note(id).unwrap();
    assert!(titles(&vault, &text("forecast")).is_empty());
}

#[test]
fn limit_and_offset() {
    let (_dir, vault) = seeded();
    let q = SearchQuery { limit: Some(1), offset: 1, ..Default::default() };
    assert_eq!(titles(&vault, &q), vec!["Dream of the sea"]);
}

#[test]
fn facets_list_values_in_use() {
    let (_dir, mut vault) = seeded();
    let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        vault.facets().unwrap(),
        Facets {
            tags: strings(&["dr", "jr", "jr/night"]),
            topics: strings(&["Dreams", "Travel"]),
            authors: strings(&["Ada", "Bob"]),
            attribute_keys: strings(&["mood"]),
        }
    );
    assert_eq!(vault.attribute_values("MOOD").unwrap(), strings(&["calm"]));

    let id = vault.search(&text("dream")).unwrap()[0].note.id;
    vault.delete_note(id).unwrap();
    let facets = vault.facets().unwrap();
    assert_eq!(facets.tags, strings(&["jr"]), "tags of deleted notes are not offered");
    assert_eq!(facets.authors, strings(&["Ada"]));
}

/// #117: a Markdown `mailto:` link is found by its scheme, whether written or imported.
#[test]
fn a_mailto_link_is_found_by_its_scheme() {
    let body = "Reach me: [Email](mailto:xyz@somedomain.com)";
    let (_dir, mut vault) = seeded();
    vault.create_note("", "Contact", body).unwrap();
    vault.import_notes(&[NewNote { folder: "", title: "Imported contact", body, created_at: 1, updated_at: 1 }]).unwrap();
    for q in ["mailto", "mailto:", "somedomain"] {
        let hits = vault.search(&text(q)).unwrap();
        let found: Vec<&str> = hits.iter().map(|h| h.note.title.as_str()).collect();
        assert_eq!(found.len(), 2, "{q}: {found:?}");
        for hit in &hits {
            assert!(hit.snippet.as_deref().unwrap().contains("\u{2}mailto\u{3}") || q == "somedomain", "{q}");
        }
    }
}

#[test]
fn word_starts_match_from_four_letters_and_shorter_is_a_whole_word() {
    let (_dir, mut vault) = seeded();
    vault.create_note("", "Letters", "a b c li").unwrap();
    // Four characters are a word start.
    assert_eq!(titles(&vault, &text("ligh")), vec!["Lighthouse", "Dream of the sea"]);
    assert_eq!(titles(&vault, &text("budg")), vec!["Meeting"]);
    // Three letters match only the word itself (#288).
    assert_eq!(titles(&vault, &text("lig")), Vec::<String>::new());
    assert_eq!(titles(&vault, &text("the")), vec!["Dream of the sea", "Lighthouse"]);
    // Two letters match only the word itself, not every word starting with them.
    assert_eq!(titles(&vault, &text("li")), vec!["Letters"]);
    assert_eq!(titles(&vault, &text("bu")), Vec::<String>::new());
    // One letter matches only the word itself, not every word starting with it.
    assert_eq!(titles(&vault, &text("l")), Vec::<String>::new());
    assert_eq!(titles(&vault, &text("b")), vec!["Letters"]);
    assert_eq!(titles(&vault, &text("walked t")), Vec::<String>::new());
    assert_eq!(titles(&vault, &text("walked th")), Vec::<String>::new());
    assert_eq!(titles(&vault, &text("walked the")), vec!["Lighthouse"]);
}

/// Notes with "9" and "years": as a phrase, apart, and reversed. "Many years" would win
/// on bm25 alone (its title matches).
fn phrases() -> (tempfile::TempDir, Vault) {
    let (dir, mut vault) = common::vault();
    vault.create_note("", "Age", "He was 9 years old when the lighthouse was built.").unwrap();
    vault.create_note("", "Many years", "9 cats over many years.").unwrap();
    vault.create_note("", "Reversed", "Years ago, at 9, we moved.").unwrap();
    vault.create_note("", "Unrelated", "Nothing to see here.").unwrap();
    (dir, vault)
}

#[test]
fn quotes_match_an_exact_phrase() {
    let (_dir, vault) = phrases();
    assert_eq!(titles(&vault, &text(r#""9 years""#)), vec!["Age"]);
    assert_eq!(titles(&vault, &text(r#""years 9""#)), Vec::<String>::new(), "word order counts");
    // An unclosed quote runs to the end, and its last word is a prefix while typing.
    assert_eq!(titles(&vault, &text(r#""9 years"#)), vec!["Age"]);
    assert_eq!(titles(&vault, &text(r#""9 year"#)), vec!["Age"]);
    assert_eq!(titles(&vault, &text(r#""9 years "#)), vec!["Age"]);
    assert_eq!(titles(&vault, &text(r#""9 y"#)), Vec::<String>::new(), "one letter is a whole word");
    // A closed quote is finished: no prefix.
    assert_eq!(titles(&vault, &text(r#""9 year""#)), Vec::<String>::new());
    // A phrase and a word together.
    assert_eq!(titles(&vault, &text(r#""9 years" lighthouse"#)), vec!["Age"]);
    assert_eq!(titles(&vault, &text(r#""9 years" cats"#)), Vec::<String>::new());
}

#[test]
fn unquoted_words_list_phrase_matches_first() {
    let (_dir, vault) = phrases();
    assert_eq!(titles(&vault, &text("9 years")), vec!["Age", "Many years", "Reversed"]);
    assert_eq!(titles(&vault, &text("9 year")), vec!["Age", "Many years", "Reversed"], "prefix while typing");
    // Paging keeps the order.
    let page = |offset| titles(&vault, &SearchQuery { text: "9 years".into(), limit: Some(1), offset, ..Default::default() });
    assert_eq!([page(0), page(1), page(2)].concat(), vec!["Age", "Many years", "Reversed"]);
    // One word has no phrase to prefer: bm25 as before.
    assert_eq!(titles(&vault, &text("years"))[0], "Many years");
}

#[test]
fn snippets_highlight_the_phrase() {
    let (_dir, vault) = phrases();
    for query in [r#""9 years""#, r#""9 year"#, "9 years"] {
        let hits = vault.search(&text(query)).unwrap();
        let snippet = hits[0].snippet.as_deref().unwrap();
        assert!(snippet.contains("\u{2}9 years\u{3}"), "{query}: {snippet}");
    }
    // Notes without the phrase still show their words.
    let hits = vault.search(&text("9 years")).unwrap();
    let snippet = hits[2].snippet.as_deref().unwrap();
    assert!(snippet.contains("\u{2}Years\u{3}") && snippet.contains("\u{2}9\u{3}"), "{snippet}");
}

/// A snippet comes from the body's own text for ASCII and accented Latin words, and
/// from the index for scripts whose folding only the index knows: either way the match
/// is marked.
#[test]
fn snippets_mark_matches_in_any_script() {
    let (_dir, mut vault) = common::vault();
    vault.create_note("", "Latin", "Een kopje koffie in het Café aan de haven.").unwrap();
    vault.create_note("", "Greek", "Καλημέρα κόσμε, ΟΔΌΣ και θάλασσα.").unwrap();
    vault.create_note("", "German", "Die Straße am Fluß entlang.").unwrap();
    vault.create_note("", "Vietnamese", "Tiếng Việt rất hay.").unwrap();
    let snippet = |t: &str| vault.search(&text(t)).unwrap().first().and_then(|h| h.snippet.clone()).unwrap_or_default();
    assert!(snippet("cafe").contains("\u{2}Café\u{3}"), "{}", snippet("cafe"));
    assert!(snippet("θάλασ").contains("\u{2}θάλασσα\u{3}"), "{}", snippet("θάλασ"));
    // Only the index knows that `ế` folds to `e`: asked for a whole word, not for a word
    // start, where it would cost the search a second pass over the index (#288).
    assert!(snippet("tieng ").contains("\u{2}Tiếng\u{3}"), "{}", snippet("tieng "));
    assert_eq!(titles(&vault, &text("tieng")), vec!["Vietnamese"], "still found");
    assert!(snippet("tieng").is_empty(), "{}", snippet("tieng"));
    assert!(snippet("strasse").is_empty() || snippet("strasse").contains('\u{2}'));
    assert!(snippet("straße").contains("\u{2}Straße\u{3}"), "{}", snippet("straße"));
    assert!(snippet("fluß").contains("\u{2}Fluß\u{3}"), "{}", snippet("fluß"));
}

#[test]
fn a_very_broad_query_lists_the_newest_matches() {
    use hush_lib::db::{NewNote, RANK_LIMIT};
    let (_dir, mut vault) = common::vault();
    let titles_owned: Vec<String> = (0..=RANK_LIMIT).map(|i| format!("Note {i}")).collect();
    let notes: Vec<NewNote> = titles_owned
        .iter()
        .map(|t| NewNote { folder: "", title: t, body: "common words here", created_at: 1, updated_at: 1 })
        .collect();
    vault.import_notes(&notes).unwrap();
    let rare = vault.create_note("", "Rare", "common and rare words").unwrap();

    let page = vault.search_page(&SearchQuery { text: "common".into(), limit: Some(3), ..Default::default() }).unwrap();
    assert!(page.newest_first);
    let ids: Vec<i64> = page.hits.iter().map(|h| h.note.id).collect();
    assert_eq!(ids, [rare, rare - 1, rare - 2], "newest (highest id) first");
    assert!(page.hits[0].snippet.as_deref().unwrap().contains("\u{2}common\u{3}"));
    // Next page continues in the same order; trashed notes stay out.
    vault.trash_note(rare - 3).unwrap();
    let next = vault
        .search_page(&SearchQuery { text: "common".into(), limit: Some(2), offset: 3, ..Default::default() })
        .unwrap();
    assert_eq!(next.hits.iter().map(|h| h.note.id).collect::<Vec<_>>(), [rare - 4, rare - 5]);
    // A page past the newest `RANK_LIMIT` matches goes on in the same order to the end.
    let last = vault
        .search_page(&SearchQuery { text: "common".into(), limit: Some(5), offset: RANK_LIMIT as u32 - 1, ..Default::default() })
        .unwrap();
    assert!(last.newest_first);
    assert_eq!(last.hits.iter().map(|h| h.note.id).collect::<Vec<_>>(), [2, 1]);

    // Narrow again: ranked.
    let page = vault.search_page(&text("rare")).unwrap();
    assert!(!page.newest_first);
    assert_eq!(page.hits.len(), 1);
}

/// A search still waiting for the vault when a newer one starts doesn't run at all.
#[test]
fn a_search_superseded_while_waiting_returns_nothing() {
    use hush_lib::session::Session;
    let (dir, vault) = seeded();
    let session = Session::default();
    session.unlock(vault, dir.path().join("vault.hush")).unwrap();
    let (older, newer) = std::thread::scope(|s| {
        // Hold the vault (as a save would) while two searches queue up behind it.
        session
            .with_vault(|_| {
                let older = s.spawn(|| session.search(|v, stop| v.search_page_until(&text("lighthouse"), stop)).unwrap());
                std::thread::sleep(std::time::Duration::from_millis(50));
                let newer = s.spawn(|| session.search(|v, stop| v.search_page_until(&text("budget"), stop)).unwrap());
                std::thread::sleep(std::time::Duration::from_millis(50));
                Ok((older, newer))
            })
            .map(|(o, n)| (o.join().unwrap(), n.join().unwrap()))
            .unwrap()
    });
    assert!(older.is_none(), "cancelled, not an error");
    assert_eq!(newer.unwrap().hits.len(), 1);
}

/// A newer search interrupts one still running on the vault; the older one returns
/// nothing instead of an error.
#[test]
fn a_newer_search_interrupts_a_running_one() {
    use hush_lib::db::NewNote;
    use hush_lib::session::Session;
    let (dir, mut vault) = common::vault();
    // Enough text that ranking a broad prefix takes a while (debug build).
    let body: String = (0..300).map(|i| format!("word{} ", i % 97)).collect();
    let titles: Vec<String> = (0..5_000).map(|i| format!("N{i}")).collect();
    let notes: Vec<NewNote> =
        titles.iter().map(|t| NewNote { folder: "", title: t, body: &body, created_at: 1, updated_at: 1 }).collect();
    vault.import_notes(&notes).unwrap();
    let session = Session::default();
    session.unlock(vault, dir.path().join("vault.hush")).unwrap();

    let mut interrupted = false;
    for _ in 0..5 {
        let (older, newer) = std::thread::scope(|s| {
            let older = s.spawn(|| session.search(|v, stop| v.search_page_until(&text("wor"), stop)));
            while !session.search_running() && !older.is_finished() {
                std::thread::yield_now();
            }
            let newer = session.search(|v, stop| v.search_page_until(&text("word5"), stop));
            (older.join().unwrap(), newer)
        });
        assert!(older.is_ok(), "an interrupted search is not an error");
        assert_eq!(newer.unwrap().unwrap().hits.len(), 200);
        if older.unwrap().is_none() {
            interrupted = true;
            break;
        }
    }
    assert!(interrupted, "the running search was never interrupted");
    // The connection works normally afterwards.
    assert_eq!(session.with_vault(|v| v.search(&text("word7"))).unwrap().len(), 200);
}

#[test]
fn min_rating_filter() {
    let (_dir, mut vault) = common::vault();
    for (title, rating) in [("One", "1"), ("Three", "3"), ("Four", "4"), ("Five", "5"), ("Half", "4.5")] {
        vault.create_note("", title, &format!("---\nrating: {rating}\n---\nlighthouse")).unwrap();
    }
    vault.create_note("", "Unrated", "lighthouse").unwrap();
    let q = |min: Option<u8>, t: &str| SearchQuery { min_rating: min, text: t.into(), ..Default::default() };
    let mut four = titles(&vault, &q(Some(4), ""));
    four.sort();
    assert_eq!(four, ["Five", "Four"]);
    let mut with_text = titles(&vault, &q(Some(4), "lighthouse"));
    with_text.sort();
    assert_eq!(with_text, ["Five", "Four"]);
    assert_eq!(titles(&vault, &q(Some(1), "")).len(), 4, "unrated and invalid never match");
    assert_eq!(titles(&vault, &q(None, "")).len(), 6);
    assert_eq!(titles(&vault, &q(Some(0), "")).len(), 6, "0 is no filter");
    let rated: Vec<Option<u8>> = vault.search(&q(Some(5), "")).unwrap().into_iter().map(|h| h.note.rating).collect();
    assert_eq!(rated, [Some(5)], "summaries carry the rating");
}

#[test]
fn read_status_filter() {
    let (_dir, mut vault) = common::vault();
    let mut ids = Vec::new();
    for (folder, title) in [("a", "Fresh"), ("a", "Half"), ("a", "Done"), ("b", "Other fresh"), ("b", "Other done")] {
        ids.push(vault.create_note(folder, title, "lighthouse").unwrap());
    }
    vault.create_note("a", "Elsewhere", "nothing").unwrap();
    vault.set_read_status(&[ids[1]], ReadStatus::PartlyRead).unwrap();
    vault.set_read_status(&[ids[2], ids[4]], ReadStatus::Read).unwrap();

    fn sorted_in(vault: &Vault, filter: Option<ReadFilter>, text: &str, folder: Option<&str>) -> Vec<String> {
        let q = SearchQuery { read_status: filter, text: text.into(), folder: folder.map(Into::into), ..Default::default() };
        let mut t = titles(vault, &q);
        t.sort();
        t
    }
    use ReadFilter::*;
    assert_eq!(sorted_in(&vault, Some(Unread), "", None), ["Elsewhere", "Fresh", "Other fresh"]);
    assert_eq!(sorted_in(&vault, Some(PartlyRead), "", None), ["Half"]);
    assert_eq!(sorted_in(&vault, Some(Read), "", None), ["Done", "Other done"]);
    assert_eq!(sorted_in(&vault, Some(NotFinished), "", None), ["Elsewhere", "Fresh", "Half", "Other fresh"]);
    assert_eq!(sorted_in(&vault, None, "", None).len(), 6);

    assert_eq!(sorted_in(&vault, Some(Unread), "lighthouse", None), ["Fresh", "Other fresh"]);
    assert_eq!(sorted_in(&vault, Some(PartlyRead), "lighthouse", None), ["Half"]);
    assert_eq!(sorted_in(&vault, Some(Read), "lighthouse", None), ["Done", "Other done"]);
    assert_eq!(sorted_in(&vault, Some(NotFinished), "lighthouse", None), ["Fresh", "Half", "Other fresh"]);

    assert_eq!(sorted_in(&vault, Some(NotFinished), "", Some("a")), ["Elsewhere", "Fresh", "Half"]);
    assert_eq!(sorted_in(&vault, Some(Read), "", Some("b")), ["Other done"]);
    assert_eq!(sorted_in(&vault, Some(Read), "lighthouse", Some("a")), ["Done"]);
    assert_eq!(sorted_in(&vault, Some(Unread), "lighthouse", Some("b")), ["Other fresh"]);

    // With another filter that picks its own index.
    vault.update_body(ids[2], "---\nrating: 5\n---\nlighthouse").unwrap();
    let q = SearchQuery { read_status: Some(Read), min_rating: Some(4), ..Default::default() };
    assert_eq!(titles(&vault, &q), ["Done"]);

    let statuses: Vec<ReadStatus> =
        vault.search(&SearchQuery { read_status: Some(Read), ..Default::default() }).unwrap().into_iter().map(|h| h.note.read_status).collect();
    assert_eq!(statuses, [ReadStatus::Read, ReadStatus::Read], "summaries carry the status");
    // Trashed notes never match.
    vault.trash_note(ids[4]).unwrap();
    assert_eq!(sorted_in(&vault, Some(Read), "", None), ["Done"]);
}

/// Each read-status filter without search text at 1M notes, 1% partly read and 5% read,
/// against the same page without a filter (issue #124). Only runs on request:
///
/// ```text
/// cargo test --release --manifest-path src-tauri/Cargo.toml --test search -- --ignored --nocapture read_status
/// ```
#[test]
#[ignore = "timing: builds a 1M-note vault"]
fn read_status_filter_at_1m_notes() {
    const NOTES: usize = 1_000_000;
    let (_dir, mut vault) = common::vault();
    let notes: Vec<(String, String, String)> =
        (0..NOTES).map(|i| (format!("f{}", i % 50_000), format!("Note {i}"), format!("note {i}"))).collect();
    let mut ids = Vec::with_capacity(NOTES);
    for chunk in notes.chunks(10_000) {
        let batch: Vec<NewNote> = chunk
            .iter()
            .enumerate()
            .map(|(j, (f, t, b))| NewNote { folder: f, title: t, body: b, created_at: j as i64, updated_at: j as i64 })
            .collect();
        ids.extend(vault.import_notes(&batch).unwrap().into_iter().map(|r| r.unwrap()));
    }
    let partly: Vec<i64> = ids.iter().copied().step_by(100).collect();
    let read: Vec<i64> = ids.iter().copied().skip(1).step_by(20).collect();
    vault.set_read_status(&partly, ReadStatus::PartlyRead).unwrap();
    vault.set_read_status(&read, ReadStatus::Read).unwrap();
    for (name, filter, folder) in [
        ("none", None, None),
        ("unread", Some(ReadFilter::Unread), None),
        ("partly read", Some(ReadFilter::PartlyRead), None),
        ("read", Some(ReadFilter::Read), None),
        ("not finished", Some(ReadFilter::NotFinished), None),
        ("none, folder f7", None, Some("f7")),
        ("not finished, folder f7", Some(ReadFilter::NotFinished), Some("f7")),
        ("not finished, text \"note 12\"", Some(ReadFilter::NotFinished), None),
    ] {
        let text = if name.contains("text") { "note 12" } else { "" };
        let q = SearchQuery { read_status: filter, folder: folder.map(Into::into), text: text.into(), limit: Some(500), ..Default::default() };
        let mut times = Vec::new();
        for _ in 0..5 {
            let t = std::time::Instant::now();
            let hits = vault.search(&q).unwrap();
            times.push(t.elapsed());
            assert!(!hits.is_empty(), "{name}");
        }
        times.sort();
        println!("read status {name} at 1M notes: first page median {:?}, all {times:?}", times[2]);
    }
}

/// The "★ 4+" filter alone at 1M notes, 1% of them rated (issue #56). Ignored, so it
/// only runs on request:
///
/// ```text
/// cargo test --release --manifest-path src-tauri/Cargo.toml --test search -- --ignored --nocapture
/// ```
#[test]
#[ignore = "timing: builds a 1M-note vault"]
fn min_rating_filter_at_1m_notes() {
    const NOTES: usize = 1_000_000;
    let (_dir, mut vault) = common::vault();
    let notes: Vec<(String, String, String)> = (0..NOTES)
        .map(|i| {
            let body = if i % 100 == 0 { format!("---\nrating: {}\n---\nnote {i}", i / 100 % 5 + 1) } else { format!("note {i}") };
            (format!("f{}", i % 50_000), format!("Note {i}"), body)
        })
        .collect();
    for chunk in notes.chunks(10_000) {
        let batch: Vec<NewNote> = chunk
            .iter()
            .enumerate()
            .map(|(j, (f, t, b))| NewNote { folder: f, title: t, body: b, created_at: j as i64, updated_at: j as i64 })
            .collect();
        vault.import_notes(&batch).unwrap();
    }
    let q = SearchQuery { min_rating: Some(4), limit: Some(500), ..Default::default() };
    let mut times = Vec::new();
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let hits = vault.search(&q).unwrap();
        times.push(t.elapsed());
        assert_eq!(hits.len(), 500);
        assert!(hits.iter().all(|h| h.note.rating >= Some(4)));
    }
    times.sort();
    println!("min_rating = 4 at 1M notes (10k rated, 4k at 4+): first page median {:?}, all {times:?}", times[2]);
}

/// What preferring phrase matches costs at 1M notes: `9 years` (9,091 notes have both
/// words, 4,546 the phrase, so it is ranked) against the same words without the phrase
/// order (`"9" years`), and `many years` (100,000 matches, newest first, where the
/// phrase is not read). Only runs on request:
///
/// ```text
/// cargo test --release --manifest-path src-tauri/Cargo.toml --test search -- --ignored --nocapture phrase
/// ```
#[test]
#[ignore = "timing: builds a 1M-note vault"]
fn phrase_order_at_1m_notes() {
    const NOTES: usize = 1_000_000;
    let (_dir, mut vault) = common::vault();
    let notes: Vec<(String, String, String)> = (0..NOTES)
        .map(|i| {
            let words = match (i % 220 == 0, i % 110 == 0, i % 10 == 0, i % 11 == 0) {
                (true, ..) => "he was 9 years old",
                (_, true, ..) => "9 cats over many years",
                (_, _, true, _) => "it took many years",
                (.., true) => "aged 9 then",
                _ => "nothing to see",
            };
            (format!("f{}", i % 50_000), format!("Note {i}"), format!("entry {i}: {words}, and more text after it"))
        })
        .collect();
    for chunk in notes.chunks(10_000) {
        let batch: Vec<NewNote> = chunk
            .iter()
            .enumerate()
            .map(|(j, (f, t, b))| NewNote { folder: f, title: t, body: b, created_at: j as i64, updated_at: j as i64 })
            .collect();
        vault.import_notes(&batch).unwrap();
    }
    // A quote anywhere turns the phrase order off, so `"9" years` is the old query.
    for query in ["9 years", r#""9" years"#, "9 years ", r#""9" "years""#, r#""9 years""#, "many years", r#""many" years"#] {
        let q = SearchQuery { text: query.into(), ..Default::default() };
        let mut times = Vec::new();
        let mut page = None;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            page = Some(vault.search_page(&q).unwrap());
            times.push(t.elapsed());
        }
        let page = page.unwrap();
        times.sort();
        println!("{query:>18}: median {:?}, newest first {}, all {times:?}", times[2], page.newest_first);
        if query == "9 years" {
            assert!(page.hits[0].snippet.as_deref().unwrap().contains("\u{2}9 years\u{3}"));
        }
    }
}

/// A folder holding a small part of the vault is searched through its own notes (see
/// `Vault::word_ranking`); a large one by joining the matches to their notes. Both give
/// the folder's live matches, subfolders included, with the other filters applied.
#[test]
fn text_search_in_a_small_and_in_a_large_folder() {
    let (_dir, mut vault) = common::vault();
    let other: Vec<String> = (0..20).map(|i| format!("Other {i}")).collect();
    let notes: Vec<NewNote> =
        other.iter().map(|t| NewNote { folder: "archive", title: t, body: "a lighthouse far away", created_at: 1, updated_at: 1 }).collect();
    vault.import_notes(&notes).unwrap();
    vault.create_note("trips", "Coast", "---\nauthor: Ada\n---\nThe lighthouse at the coast. #sea").unwrap();
    vault.create_note("trips/2020", "Fog", "---\nauthor: Bob\n---\nA lighthouse in the fog.").unwrap();
    vault.create_note("trips", "Hills", "No tower here.").unwrap();
    let gone = vault.create_note("trips", "Gone", "A lighthouse, trashed.").unwrap();
    vault.trash_note(gone).unwrap();
    vault.create_note("trips2", "Elsewhere", "A lighthouse in a folder with a longer name.").unwrap();

    let in_folder = |folder: &str, text: &str| SearchQuery { text: text.into(), folder: Some(folder.into()), ..Default::default() };
    let sorted = |q: &SearchQuery| {
        let mut t = titles(&vault, q);
        t.sort();
        t
    };
    // 3 live notes of 24: the small-folder way.
    assert_eq!(sorted(&in_folder("trips", "lighthouse")), ["Coast", "Fog"]);
    assert_eq!(sorted(&in_folder("trips", "lightho")), ["Coast", "Fog"], "a word start");
    assert_eq!(sorted(&in_folder("TRIPS/2020", "lighthouse")), ["Fog"], "folders ignore case");
    assert_eq!(sorted(&SearchQuery { author: Some("ada".into()), ..in_folder("trips", "lighthouse") }), ["Coast"]);
    assert_eq!(sorted(&SearchQuery { tags: vec!["sea".into()], ..in_folder("trips", "lighthouse") }), ["Coast"]);
    assert_eq!(sorted(&in_folder("trips", "tower")), ["Hills"]);
    assert!(sorted(&in_folder("trips", "budget")).is_empty());
    let hit = &vault.search(&in_folder("trips/2020", "lighthouse")).unwrap()[0];
    assert!(hit.snippet.as_deref().unwrap().contains("\u{2}lighthouse\u{3}"));
    // 20 of 24: the large-folder way.
    assert_eq!(sorted(&in_folder("archive", "lighthouse")).len(), 20);
    assert!(sorted(&in_folder("archive", "coast")).is_empty());
}
