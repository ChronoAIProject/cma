use layer2_core::{ActivityOutcome, SubjectId};

use super::*;

#[test]
fn activity_request_projection_and_disposition_are_minimal_and_compatible() {
    let timed = disposition(
        &ActivityOutcome::Succeeded,
        202,
        Some(Duration::from_micros(19_123)),
    )
    .unwrap();
    assert_eq!(
        timed,
        doc! {
            "record.outcome": {"status": "succeeded"},
            "record.detail.http_status": "202",
            "record.detail.duration_ms": "19",
        }
    );
    let untimed = disposition(&ActivityOutcome::Succeeded, 202, None).unwrap();
    assert!(!untimed.contains_key("record.detail.duration_ms"));
    let projection = summary_projection(true);
    assert_eq!(
        projection,
        doc! {
            "_id": 1, "document_schema_version": 1, "recorded_at": 1,
            "record.id": 1, "record.at": 1, "record.actor": 1, "record.action": 1,
            "record.outcome": 1, "record.detail.activity_channel": 1,
            "record.detail.request_method": 1, "record.detail.request_route": 1,
            "record.detail.http_status": 1, "record.detail.duration_ms": 1,
        }
    );
}

#[test]
fn stored_records_and_cursors_round_trip_without_secret_inference() {
    let record = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded)
        .by(SubjectId::new("subject-a"));
    let stored = ActivityDoc::from_record(&record);
    assert_eq!(stored.document_schema_version, DOCUMENT_SCHEMA_VERSION);
    let cursor = stored.cursor();
    let (at, id) = decode_cursor(&cursor).unwrap();
    assert_eq!(at, stored.recorded_at);
    assert_eq!(id, stored.id);
    assert_eq!(stored.record, record);
}

#[test]
fn activity_document_keeps_the_v1_envelope_and_nested_record() {
    let record = ActivityRecord {
        id: ActivityId("act_fixture".into()),
        at: "2026-01-01T00:00:00Z".into(),
        recorded_at: Some("2025-12-30T00:00:00Z".into()),
        actor: Some(SubjectId::new("owner-a")),
        action: ActivityAction::Read,
        target: None,
        outcome: ActivityOutcome::Succeeded,
        detail: Default::default(),
    };
    let mut entry = ActivityDoc::from_record(&record);
    entry.recorded_at = DateTime::from_millis(1_767_225_600_001);
    assert_eq!(
        mongodb::bson::serialize_to_document(&entry).unwrap(),
        doc! {
            "_id": "act_fixture",
            "document_schema_version": 1_i64,
            "recorded_at": DateTime::from_millis(1_767_225_600_001),
            "record": {
                "id": "act_fixture",
                "at": "2026-01-01T00:00:00Z",
                "actor": "owner-a",
                "action": "read",
                "target": Bson::Null,
                "outcome": {"status": "succeeded"},
                "detail": {},
            },
        }
    );
    assert_eq!(entry.cursor(), "1767225600001:act_fixture");
}

#[test]
fn malformed_cursors_are_rejected() {
    for value in ["", "123", "nope:id", "123:"] {
        assert!(decode_cursor(value).is_err(), "accepted {value:?}");
    }
}

#[tokio::test]
async fn rounded_empty_windows_return_without_contacting_mongodb() {
    let options = mongodb::options::ClientOptions::builder()
        .hosts(vec![mongodb::options::ServerAddress::Tcp {
            host: "127.0.0.1".into(),
            port: Some(1),
        }])
        .server_selection_timeout(Duration::from_millis(10))
        .build();
    let client = Client::with_options(options).unwrap();
    for (audit, global) in [(false, false), (false, true), (true, false), (true, true)] {
        let store = MongoActivityStore {
            entries: client.database("fixture").collection(ACTIVITY),
            indexes: schema::PageIndexes { audit, global },
            retention: Duration::from_secs(86400),
        };
        for cursor in [None, Some("1700000000001:act_fixture".into())] {
            let query = ActivityQuery {
                recorded_from: Some("2023-11-14T22:13:20.000001Z".into()),
                recorded_before: Some("2023-11-14T22:13:20.000002Z".into()),
                exclude_successful_reads: true,
                cursor,
                ..Default::default()
            };
            query.validate().unwrap();
            assert_eq!(
                query.recorded_bounds_ms().unwrap(),
                (Some(1_700_000_000_001), Some(1_700_000_000_001))
            );
            let full = store.list(&query).await.unwrap();
            let summary = store.list_summaries(&query).await.unwrap();
            assert!(full.items.is_empty() && full.next_cursor.is_none());
            assert!(summary.items.is_empty() && summary.next_cursor.is_none());
        }
    }
}

#[test]
fn recorded_range_bound_matches_compound_index_order_without_timestamp_arithmetic() {
    for from in [i64::MIN, -1, 0, 1_700_000_000_000, i64::MAX] {
        let global = recorded_range_bound(from, false);
        assert_eq!(
            global.keys().map(String::as_str).collect::<Vec<_>>(),
            ["recorded_at", "_id"]
        );
        assert_eq!(
            global
                .get_datetime("recorded_at")
                .unwrap()
                .timestamp_millis(),
            from
        );
        assert_eq!(global.get("_id"), Some(&Bson::MinKey));

        let audit = recorded_range_bound(from, true);
        assert_eq!(
            audit.keys().map(String::as_str).collect::<Vec<_>>(),
            ["recorded_at", "_id", "record.action"]
        );
        assert_eq!(audit.get("recorded_at"), global.get("recorded_at"));
        assert_eq!(audit.get("_id"), Some(&Bson::MinKey));
        assert_eq!(audit.get("record.action"), Some(&Bson::MaxKey));
    }
}

#[test]
fn recorded_range_start_uses_the_cursor_only_below_the_exclusive_upper_bound() {
    for audit in [false, true] {
        assert!(recorded_range_start(None, None, audit).is_none());
        for before in [i64::MIN, 0, 1_700_000_000_000, i64::MAX] {
            assert_eq!(
                recorded_range_start(None, Some(before), audit),
                Some(recorded_range_bound(before, audit))
            );
            for at in [i64::MIN, -1, 0, 1_700_000_000_000, i64::MAX] {
                let boundary = Some((DateTime::from_millis(at), "act_fixture"));
                let mut cursor =
                    doc! {"recorded_at": DateTime::from_millis(at), "_id": "act_fixture"};
                if audit {
                    cursor.insert("record.action", Bson::MaxKey);
                }
                assert_eq!(
                    recorded_range_start(boundary, None, audit),
                    Some(cursor.clone())
                );
                let expected = if at < before {
                    cursor
                } else {
                    recorded_range_bound(before, audit)
                };
                assert_eq!(
                    recorded_range_start(boundary, Some(before), audit),
                    Some(expected)
                );
            }
        }
    }
}
