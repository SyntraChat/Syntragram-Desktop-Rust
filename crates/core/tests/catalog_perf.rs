//! Run with: cargo test -p syntragram-core --release --locked --test catalog_perf -- --ignored --nocapture
use serde_json::json;
use std::{hint::black_box, time::Instant};
use syntragram_core::live::{CHAT_LIMIT, CHAT_ROWS_PER_PAGE, Catalog, Chat, List};

const SAMPLES: usize = 7;
const PAGES_PER_SAMPLE: usize = 240;
const EVENTS_PER_PAGE: usize = 24;

#[test]
#[ignore = "opt-in timing fixture"]
fn large_catalog_page_refresh() {
    let mut catalog = Catalog::default();
    for index in 0..CHAT_LIMIT {
        let chat_id = index as i64 + 1;
        let label = if index.is_multiple_of(2) {
            "Studio"
        } else {
            "Project"
        };
        let chat = Chat::decode(&json!({
            "id":chat_id,
            "title":format!("{label} discussion {index:04}"),
            "positions":[{
                "list":{"@type":"chatListMain"},
                "order":(index * 2077 % CHAT_LIMIT) + 1,
                "is_pinned":index.is_multiple_of(97)
            }]
        }))
        .unwrap();
        assert!(catalog.insert(chat));
    }

    for (label, query, offset) in [
        ("first", "", 0),
        ("middle", "", 25 * CHAT_ROWS_PER_PAGE),
        ("last (clamped)", "", usize::MAX),
        ("filtered middle", "studio", 12 * CHAT_ROWS_PER_PAGE),
    ] {
        let mut samples = [0.0; SAMPLES];
        for elapsed in &mut samples {
            let start = Instant::now();
            for page in 0..PAGES_PER_SAMPLE {
                for event in 0..EVENTS_PER_PAGE {
                    let index = (page * EVENTS_PER_PAGE + event).wrapping_mul(1877) % CHAT_LIMIT;
                    let chat = catalog.0.get_mut(&(index as i64 + 1)).unwrap();
                    chat.unread = (page % 11) as i32;
                    chat.marked_unread = (page + event).is_multiple_of(17);
                    chat.last(&json!({
                        "id":(page * EVENTS_PER_PAGE + event + 1),
                        "chat_id":chat.id,
                        "content":{"@type":"messageText","text":{"text":"Synthetic status burst"}}
                    }));
                    chat.update_position(&json!({
                        "list":{"@type":"chatListMain"},
                        "order":CHAT_LIMIT + page * EVENTS_PER_PAGE + event + 1,
                        "is_pinned":index.is_multiple_of(97)
                    }));
                }
                let snapshot = catalog.page(List::Main, query, offset);
                assert_eq!(snapshot.loaded, CHAT_LIMIT);
                assert_eq!(
                    snapshot.matches,
                    if query.is_empty() {
                        CHAT_LIMIT
                    } else {
                        CHAT_LIMIT / 2
                    }
                );
                black_box(snapshot);
            }
            *elapsed = start.elapsed().as_secs_f64() * 1_000_000.0 / PAGES_PER_SAMPLE as f64;
        }
        samples.sort_unstable_by(f64::total_cmp);
        println!(
            "{label:>16}: {:7.1} us/page median [{:.1}–{:.1}], {SAMPLES} × {PAGES_PER_SAMPLE} pages, {EVENTS_PER_PAGE} events/page",
            samples[SAMPLES / 2],
            samples[0],
            samples[SAMPLES - 1]
        );
    }
}

#[test]
fn catalog_pages_match_a_full_sort_with_ties_updates_and_clamping() {
    let mut catalog = Catalog::default();
    for index in 1..=513_i64 {
        let order = (index * 43 % 193) + 1;
        let archived = index % 7 == 0;
        let title = if index % 5 == 0 { "Studio" } else { "Project" };
        let mut chat = Chat::decode(&json!({
            "id":index,
            "title":title,
            "unread_count":index % 9,
            "is_marked_as_unread":index % 11 == 0,
            "positions":[{
                "list":{"@type":if archived {"chatListArchive"} else {"chatListMain"}},
                "order":order,
                "is_pinned":index % 17 == 0
            }]
        }))
        .unwrap();
        if index % 3 == 0 {
            chat.summary = "Draft from the STUDIO".into();
        }
        assert!(catalog.insert(chat));
    }

    catalog.0.get_mut(&12).unwrap().update_position(&json!({
        "list":{"@type":"chatListMain"},"order":999,"is_pinned":true
    }));
    catalog.0.get_mut(&15).unwrap().update_position(&json!({
        "list":{"@type":"chatListMain"},"order":0,"is_pinned":false
    }));

    for list in [List::Main, List::Archive, List::Folder(99)] {
        let loaded: Vec<_> = catalog
            .0
            .values()
            .filter(|chat| chat.position(list).order != 0)
            .collect();
        for query in ["", "studio", "project", "unmatched"] {
            let mut reference: Vec<_> = loaded
                .iter()
                .copied()
                .filter(|chat| {
                    query.is_empty()
                        || chat.title.to_ascii_lowercase().contains(query)
                        || chat.summary.to_ascii_lowercase().contains(query)
                })
                .collect();
            reference.sort_unstable_by_key(|chat| {
                std::cmp::Reverse((chat.position(list).order, chat.id))
            });
            for offset in [0, 1, CHAT_ROWS_PER_PAGE, 2 * CHAT_ROWS_PER_PAGE, usize::MAX] {
                let expected_offset = offset.min(
                    reference.len().saturating_sub(1) / CHAT_ROWS_PER_PAGE * CHAT_ROWS_PER_PAGE,
                );
                let actual = catalog.page(list, query, offset);
                let expected: Vec<_> = reference
                    .iter()
                    .skip(expected_offset)
                    .take(CHAT_ROWS_PER_PAGE)
                    .map(|chat| {
                        (
                            chat.id,
                            chat.title.as_str(),
                            chat.summary.as_str(),
                            chat.unread,
                            chat.marked_unread,
                            chat.position(list).pinned,
                        )
                    })
                    .collect();
                let rows: Vec<_> = actual
                    .rows
                    .iter()
                    .map(|row| {
                        (
                            row.id,
                            row.title.as_str(),
                            row.summary.as_str(),
                            row.unread,
                            row.marked_unread,
                            row.pinned,
                        )
                    })
                    .collect();
                assert_eq!(actual.offset, expected_offset);
                assert_eq!(actual.loaded, loaded.len());
                assert_eq!(actual.matches, reference.len());
                assert_eq!(rows, expected);
            }
        }
    }
}
