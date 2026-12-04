use super::*;
use crate::store::migrations::activity_audit_index;
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::{Arc, Mutex};

const FROM_MS: i64 = 1_700_000_000_000;
const BEFORE_MS: i64 = FROM_MS + 100;
const HISTORY: usize = 4096;

pub(super) fn query() -> ActivityQuery {
    let time = |ms| DateTime::from_millis(ms).try_to_rfc3339_string().unwrap();
    ActivityQuery {
        recorded_from: Some(time(FROM_MS)),
        recorded_before: Some(time(BEFORE_MS)),
        exclude_successful_reads: true,
        limit: 50,
        ..Default::default()
    }
}

pub(super) fn expected_ids(count: usize) -> Vec<String> {
    (0..count).rev().map(|i| row(10_000 + i * 2).id.0).collect()
}

pub(super) async fn seed(db: &Database, audit: bool, count: usize) {
    let collection = db.collection::<Document>(ACTIVITY);
    collection
        .create_index(
            IndexModel::builder()
                .keys(doc! {"recorded_at":-1,"_id":-1})
                .options(
                    IndexOptions::builder()
                        .name("activity_recorded_at_id_desc".to_owned())
                        .build(),
                )
                .build(),
        )
        .await
        .unwrap();
    if audit {
        activity_audit_index::prepare_for_test(db).await;
    }
    // Audit rows outside both ends make an unbounded scan fail the key budget.
    for (start, at) in [(0, FROM_MS - 1), (20_000, BEFORE_MS)] {
        collection
            .insert_many((start..start + HISTORY).map(|id| {
                let mut entry = document(id, DateTime::from_millis(at));
                entry
                    .get_document_mut("record")
                    .unwrap()
                    .insert("action", "update");
                entry
            }))
            .await
            .unwrap();
    }
    let mut entries = Vec::new();
    for i in 0..count {
        // Ties cross the page boundary; the 52-row cursor is exactly at FROM_MS.
        let at = DateTime::from_millis(FROM_MS + (i / 3) as i64);
        for successful_read in [false, true] {
            let id = 10_000 + i * 2 + usize::from(successful_read);
            let mut entry = document(id, at);
            let record = entry.get_document_mut("record").unwrap();
            let (action, status) = if successful_read {
                (["read", "list", "gateway_record_read"][i % 3], "succeeded")
            } else {
                match i % 6 {
                    0 => ("update", "succeeded"),
                    1 => ("read", "failed"),
                    2 => ("list", "refused"),
                    3 => ("gateway_record_read", "failed"),
                    4 => ("configure", "succeeded"),
                    _ => ("delete", "succeeded"),
                }
            };
            record.insert("action", action);
            let mut outcome = doc! {"status":status};
            if status != "succeeded" {
                outcome.insert("code", "fixture");
            }
            record.insert("outcome", outcome);
            if i.is_multiple_of(2) {
                record.insert("actor", mongodb::bson::Bson::Null);
            }
            record.get_document_mut("detail").unwrap().insert(
                "activity_channel",
                ["web", "api", "cli", "service", "unknown"][i % 5],
            );
            entries.push(entry);
        }
    }
    collection.insert_many(entries).await.unwrap();
}

async fn assert_scan(db: &Database, mut command: Document, audit: bool, returned: usize) {
    if audit {
        assert_eq!(
            command.get_str("hint").unwrap(),
            activity_audit_index::INDEX
        );
    } else {
        assert_eq!(
            command.get_document("hint").unwrap(),
            &doc! {"recorded_at":-1,"_id":-1}
        );
    }
    assert_eq!(command.get_i64("limit").unwrap(), 51);
    assert_eq!(command.get_i32("maxTimeMS").unwrap(), 5000);
    assert!(!command.contains_key("skip"));
    for key in ["$db", "lsid", "$clusterTime", "readConcern"] {
        command.remove(key);
    }
    let explain = db
        .run_command(doc! {"explain":command,"verbosity":"executionStats"})
        .await
        .unwrap();
    let stats = explain.get_document("executionStats").unwrap();
    let number = |key| {
        stats
            .get_i64(key)
            .or_else(|_| stats.get_i32(key).map(i64::from))
            .unwrap()
    };
    assert_eq!(number("nReturned"), returned as i64, "{explain:?}");
    // The global index also visits the interleaved successful reads and cursor.
    let budget = if audit {
        returned + 2
    } else {
        returned * 2 + 4
    } as i64;
    for metric in ["totalKeysExamined", "totalDocsExamined"] {
        assert!(
            number(metric) <= budget,
            "{metric} exceeds {budget}: {explain:?}"
        );
    }
}

type Commands = Arc<Mutex<Vec<Document>>>;

async fn monitored_client() -> (Client, Commands) {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let seen = commands.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "find" && event.command.get_str("find").ok() == Some(ACTIVITY)
            {
                seen.lock().unwrap().push(event.command);
            }
        }
    }));
    (Client::with_options(options).unwrap(), commands)
}

async fn assert_page(
    db: &Database,
    store: &MongoActivityStore,
    commands: &Commands,
    query: &ActivityQuery,
    audit: bool,
    expected: &[String],
    has_more: bool,
) -> Option<String> {
    commands.lock().unwrap().clear();
    let full = store.list(query).await.unwrap();
    let summary = store.list_summaries(query).await.unwrap();
    assert_eq!(summary.next_cursor, full.next_cursor);
    assert_eq!(
        summary.items,
        full.items
            .into_iter()
            .map(ActivitySummary::from)
            .collect::<Vec<_>>()
    );
    assert_eq!(summary.next_cursor.is_some(), has_more);
    assert_eq!(
        summary
            .items
            .into_iter()
            .map(|item| item.id.0)
            .collect::<Vec<_>>(),
        expected
    );
    let observed = commands.lock().unwrap().clone();
    assert_eq!(observed.len(), 2);
    for command in observed {
        assert_scan(db, command, audit, expected.len() + usize::from(has_more)).await;
    }
    summary.next_cursor
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn historical_audit_pages_bound_short_final_scans_on_both_indexes() {
    let (client, commands) = monitored_client().await;
    for audit in [false, true] {
        for count in [70, 52, 2] {
            let name = format!("cma_activity_range_{}", uuid::Uuid::new_v4().simple());
            let db = client.database(&name);
            seed(&db, audit, count).await;
            let store = MongoActivityStore::open(&client, &name, Duration::from_secs(86400))
                .await
                .unwrap();
            let mut query = query();
            let expected = expected_ids(count);
            for offset in (0..count).step_by(50) {
                let end = (offset + 50).min(count);
                query.cursor = assert_page(
                    &db,
                    &store,
                    &commands,
                    &query,
                    audit,
                    &expected[offset..end],
                    end < count,
                )
                .await;
            }

            // An exhausted cursor must not invert min/max or repeat the lower edge.
            for at in [FROM_MS, FROM_MS - 1] {
                query.cursor = Some(format!("{at}:act_000010000"));
                let page = store.list_summaries(&query).await.unwrap();
                assert!(page.items.is_empty() && page.next_cursor.is_none());
            }
            db.drop().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn historical_audit_pages_handle_one_sided_and_absent_bounds() {
    let (client, commands) = monitored_client().await;
    for audit in [false, true] {
        let name = format!("cma_activity_range_{}", uuid::Uuid::new_v4().simple());
        let db = client.database(&name);
        seed(&db, audit, 52).await;
        let store = MongoActivityStore::open(&client, &name, Duration::from_secs(86400))
            .await
            .unwrap();
        for (has_from, has_before) in [(true, false), (false, true), (false, false)] {
            let mut query = query();
            if !has_from {
                query.recorded_from = None;
            }
            if !has_before {
                query.recorded_before = None;
            }
            let mut expected = Vec::new();
            if !has_before {
                expected.extend((20_000..20_000 + HISTORY).rev().map(|i| row(i).id.0));
            }
            expected.extend(expected_ids(52));
            if !has_from {
                expected.extend((0..HISTORY).rev().map(|i| row(i).id.0));
            }
            for offset in [0, 50] {
                query.cursor = assert_page(
                    &db,
                    &store,
                    &commands,
                    &query,
                    audit,
                    &expected[offset..offset + 50],
                    true,
                )
                .await;
                let observed = commands.lock().unwrap();
                for command in observed.iter() {
                    assert_eq!(command.contains_key("min"), has_before || offset > 0);
                    assert_eq!(command.contains_key("max"), has_from);
                }
            }
            // Seek to the last two rows to exercise EOF at the sole lower bound.
            let at = if has_from { FROM_MS } else { FROM_MS - 1 };
            query.cursor = Some(format!("{at}:{}", expected[expected.len() - 3]));
            assert_page(
                &db,
                &store,
                &commands,
                &query,
                audit,
                &expected[expected.len() - 2..],
                false,
            )
            .await;
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn historical_audit_pages_clamp_cursors_at_or_above_before() {
    let (client, commands) = monitored_client().await;
    for audit in [false, true] {
        let name = format!("cma_activity_range_{}", uuid::Uuid::new_v4().simple());
        let db = client.database(&name);
        seed(&db, audit, 2).await;
        let store = MongoActivityStore::open(&client, &name, Duration::from_secs(86400))
            .await
            .unwrap();
        for has_from in [false, true] {
            let mut query = query();
            let mut expected = expected_ids(2);
            if !has_from {
                query.recorded_from = None;
                expected.extend((HISTORY - 48..HISTORY).rev().map(|i| row(i).id.0));
            }
            for at in [BEFORE_MS, BEFORE_MS + 1] {
                query.cursor = Some(format!("{at}:act_999999999"));
                assert_page(&db, &store, &commands, &query, audit, &expected, !has_from).await;
                let observed = commands.lock().unwrap();
                for command in observed.iter() {
                    let min = command.get_document("min").unwrap();
                    assert_eq!(
                        min.get_datetime("recorded_at").unwrap().timestamp_millis(),
                        BEFORE_MS
                    );
                    assert_eq!(min.get("_id"), Some(&mongodb::bson::Bson::MinKey));
                }
            }
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn historical_audit_pages_return_empty_for_submillisecond_windows() {
    let (client, commands) = monitored_client().await;
    for audit in [false, true] {
        let name = format!("cma_activity_range_{}", uuid::Uuid::new_v4().simple());
        let db = client.database(&name);
        seed(&db, audit, 2).await;
        let store = MongoActivityStore::open(&client, &name, Duration::from_secs(86400))
            .await
            .unwrap();
        for cursor in [None, Some(format!("{}:act_999999999", FROM_MS + 1))] {
            let query = ActivityQuery {
                recorded_from: Some("2023-11-14T22:13:20.000001Z".into()),
                recorded_before: Some("2023-11-14T22:13:20.000002Z".into()),
                cursor,
                ..query()
            };
            assert_eq!(
                query.recorded_bounds_ms().unwrap(),
                (Some(FROM_MS + 1), Some(FROM_MS + 1))
            );
            commands.lock().unwrap().clear();
            let full = store.list(&query).await.unwrap();
            let summary = store.list_summaries(&query).await.unwrap();
            assert!(full.items.is_empty() && full.next_cursor.is_none());
            assert!(summary.items.is_empty() && summary.next_cursor.is_none());
            assert!(commands.lock().unwrap().is_empty());
        }
        db.drop().await.unwrap();
    }
}
