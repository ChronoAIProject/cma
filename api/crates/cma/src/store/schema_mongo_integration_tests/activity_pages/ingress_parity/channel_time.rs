use super::*;
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::Mutex;

const CHANNEL_FIELD: &str = "record.detail.activity_channel";
const CHANNEL_INDEX: &str = "activity_channel_recorded_at_id_desc";

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn cli_sdk_time_windows_page_with_bounded_scans() {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let (client, name) = observing_client(commands.clone()).await;
    let db = client.database(&name);
    let recorded = DateTime::now().timestamp_millis() - 60_000;
    let at = |offset| DateTime::from_millis(recorded + offset);
    let time = |offset| at(offset).try_to_rfc3339_string().unwrap();

    let entries = db.collection::<Document>(ACTIVITY);
    // The matching channels are sparse even within one timestamp and among audit rows.
    entries
        .insert_many((100..4100).map(|id| {
            channel_row(
                id,
                at(1),
                "web",
                if id % 2 == 0 { "read" } else { "update" },
            )
        }))
        .await
        .unwrap();
    for (channel, start) in [("cli", 0), ("sdk", 10)] {
        entries
            .insert_many([
                channel_row(start, at(-1), channel, "update"),
                channel_row(start + 1, at(0), channel, "update"),
                channel_row(start + 2, at(0), channel, "update"),
                channel_row(start + 3, at(1), channel, "update"),
                channel_row(start + 4, at(1), channel, "read"),
                channel_row(start + 5, at(2), channel, "update"),
            ])
            .await
            .unwrap();
    }
    crate::store::migrations::activity_audit_index::prepare_for_test(&db).await;
    prepare_page_indexes(&db).await;
    let app = fixture(&client, &name, Router::new()).await;

    for (channel, start) in [("cli", 0), ("sdk", 10)] {
        for audit in [true, false] {
            let limit = if audit { 2 } else { 3 };
            let filter = format!(
                "{ACTIVITY_PATH}?channel={channel}&recorded_from={}&recorded_before={}&exclude_successful_reads={audit}&limit={limit}&view=summary",
                time(0), time(2)
            );
            let first = activity_page(&app, &filter).await;
            let path = format!("{filter}&cursor={}", first["next"].as_str().unwrap());
            let second = activity_page(&app, &path).await;
            assert!(second["next"].is_null());
            let ids = first["items"]
                .as_array()
                .unwrap()
                .iter()
                .chain(second["items"].as_array().unwrap())
                .map(|row| row["id"].as_str().unwrap())
                .collect::<Vec<_>>();
            let expected = if audit {
                vec![3, 2, 1]
            } else {
                vec![4, 3, 2, 1]
            };
            assert_eq!(
                ids,
                expected
                    .into_iter()
                    .map(|id| row(start + id).id.0)
                    .collect::<Vec<_>>()
            );
        }
    }
    let finds = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(finds.len(), 8);
    for find in finds {
        verify_scan(&db, find.clone(), 8).await;
        assert_eq!(find.get_str("hint").ok(), Some(CHANNEL_INDEX));
    }
    for channel in ["", "&channel=web"] {
        let page = activity_page(
            &app,
            &format!("{ACTIVITY_PATH}?exclude_successful_reads=true&limit=2&view=summary&recorded_before={}{channel}", time(2)),
        )
        .await;
        assert_eq!(page["items"].as_array().unwrap().len(), 2);
        assert!(page["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["channel"] == "web"));
    }
    let finds = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(finds.len(), 2);
    for find in finds {
        assert_eq!(
            find.get_str("hint").unwrap(),
            crate::store::migrations::activity_audit_index::INDEX,
        );
        verify_scan(&db, find, 8).await;
    }
    let empty = activity_page(
        &app,
        &format!(
            "{ACTIVITY_PATH}?channel=cli&recorded_from={}&recorded_before={}&view=summary",
            time(3),
            time(4)
        ),
    )
    .await;
    assert_eq!(empty["items"], json!([]));
    assert!(empty["next"].is_null());

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "{ACTIVITY_PATH}?channel=sdk&recorded_before={}",
                    time(2)
                ))
                .header(header::AUTHORIZATION, "Bearer member-fixture")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let finds = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(
        finds.len(),
        1,
        "denied request must not query Activity history"
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn global_and_unknown_time_windows_use_ordered_indexes() {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let (client, name) = observing_client(commands.clone()).await;
    let db = client.database(&name);
    let at = DateTime::from_millis(DateTime::now().timestamp_millis() - 60_000);
    let before = DateTime::from_millis(at.timestamp_millis() + 1);
    let mut null = document(6, at);
    null.get_document_mut("record")
        .unwrap()
        .get_document_mut("detail")
        .unwrap()
        .insert("activity_channel", mongodb::bson::Bson::Null);
    let entries = db.collection::<Document>(ACTIVITY);
    entries
        .insert_many([
            document(3, at),
            null,
            channel_row(9, at, "unknown", "update"),
            channel_row(12, at, "web", "update"),
            document(15, before),
        ])
        .await
        .unwrap();
    prepare_page_indexes(&db).await;
    let app = fixture(&client, &name, Router::new()).await;
    let window = format!(
        "{ACTIVITY_PATH}?recorded_from={}&recorded_before={}&limit=1",
        at.try_to_rfc3339_string().unwrap(),
        before.try_to_rfc3339_string().unwrap(),
    );
    for (channel, ids) in [
        ("", &[12, 9, 6, 3][..]),
        ("&channel=unknown", &[9, 6, 3][..]),
    ] {
        let filter = format!("{window}{channel}");
        let mut path = filter.clone();
        for (index, id) in ids.iter().enumerate() {
            let page = activity_page(&app, &path).await;
            assert_eq!(page["items"].as_array().unwrap().len(), 1);
            assert_eq!(page["items"][0]["id"], row(*id).id.0);
            if index + 1 == ids.len() {
                assert!(page["next"].is_null());
            } else {
                path = format!("{filter}&cursor={}", page["next"].as_str().unwrap());
            }
        }
    }
    let finds = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(finds.len(), 7);
    for (index, find) in finds.into_iter().enumerate() {
        if index < 4 {
            assert_eq!(
                find.get_document("hint").unwrap(),
                &doc! {"recorded_at":-1,"_id":-1}
            );
        } else {
            assert!(!find.contains_key("hint"));
        }
        verify_scan(&db, find, 8).await;
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn fractional_channel_bounds_match_with_or_without_channel_index() {
    let commands = Arc::new(Mutex::new(Vec::new()));
    let (client, name) = observing_client(commands.clone()).await;
    let db = client.database(&name);
    let second = DateTime::now().timestamp_millis().div_euclid(1_000) - 60;
    let at = |offset| DateTime::from_millis(second * 1_000 + offset);
    let exact = at(0).try_to_rfc3339_string().unwrap();
    let whole = exact.strip_suffix('Z').unwrap();
    let after = format!("{whole}.000001Z");
    let later = format!("{whole}.000002Z");
    let end = at(2).try_to_rfc3339_string().unwrap();
    db.collection::<Document>(ACTIVITY)
        .insert_many([
            channel_row(0, at(0), "cli", "update"),
            channel_row(1, at(1), "cli", "update"),
            channel_row(2, at(2), "cli", "update"),
        ])
        .await
        .unwrap();

    for indexed in [false, true] {
        if indexed {
            prepare_page_indexes(&db).await;
        }
        let app = fixture(&client, &name, Router::new()).await;
        for (from, before, expected) in [
            (&exact, &after, Some(0)),
            (&after, &end, Some(1)),
            (&after, &later, None),
        ] {
            let page = activity_page(
                &app,
                &format!(
                    "{ACTIVITY_PATH}?channel=cli&recorded_from={from}&recorded_before={before}"
                ),
            )
            .await;
            let ids = page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(ids, expected.map(|id| row(id).id.0).as_slice());
            assert!(page["next"].is_null());
        }
        let finds = std::mem::take(&mut *commands.lock().unwrap());
        assert_eq!(finds.len(), 3);
        for find in finds {
            assert_eq!(find.get_str("hint").ok(), indexed.then_some(CHANNEL_INDEX));
        }
    }
    db.drop().await.unwrap();
}

async fn observing_client(commands: Arc<Mutex<Vec<Document>>>) -> (Client, String) {
    let seen = commands;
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
    let (_, name) = database().await;
    let client = Client::with_options(options).unwrap();
    (client, name)
}

async fn activity_page(app: &Router, path: &str) -> Value {
    let (status, _, page) = request(app, "GET", path, false, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

fn channel_row(id: usize, at: DateTime, channel: &str, action: &str) -> Document {
    let mut doc = document(id, at);
    let record = doc.get_document_mut("record").unwrap();
    record.insert("action", action);
    record
        .get_document_mut("detail")
        .unwrap()
        .insert("activity_channel", channel);
    doc
}

async fn prepare_page_indexes(db: &Database) {
    db.run_command(doc! {"createIndexes": ACTIVITY, "indexes": [
        {"name": CHANNEL_INDEX, "key": {CHANNEL_FIELD: 1, "recorded_at": -1, "_id": -1}},
        {"name": "activity_recorded_at_id_desc", "key": {"recorded_at": -1, "_id": -1}}
    ]})
    .await
    .unwrap();
}

async fn verify_scan(db: &Database, mut find: Document, budget: i32) {
    for field in ["$db", "lsid", "$clusterTime", "readConcern"] {
        find.remove(field);
    }
    let result = db
        .run_command(doc! {"explain": &find, "verbosity":"executionStats"})
        .await
        .unwrap();
    let stats = result.get_document("executionStats").unwrap();
    for metric in ["totalDocsExamined", "totalKeysExamined"] {
        let count = stats.get_i32(metric).unwrap();
        assert!(count <= budget, "{metric}: {count} exceeds {budget}");
    }
    assert_eq!(find.get_i32("maxTimeMS").unwrap(), 5000);
}
