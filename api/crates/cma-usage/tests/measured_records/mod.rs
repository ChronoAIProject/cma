use cma_usage::{measured_export_keys as keys, measured_export_records as records};
use mongodb::bson::{doc, DateTime};
use records::{MeasuredRecordError, MeasuredStream};

fn stream() -> MeasuredStream {
    MeasuredStream {
        id: "00000000-0000-4000-0000-000000000001".into(),
        source_stream: "00000000-0000-4000-e000-000000000002".into(),
        source_epoch: "00000000-0000-4000-8000-000000000003".into(),
        namespace: "s/é".into(),
        owner: "owner-example".into(),
        owner_issuer: "issuer-example".into(),
        sandbox_id: "sandbox-example".into(),
        capture_start: 60,
        tracking_started_at: 59,
        next_minute: 120,
        replay_minute: 60,
        replay_turn: true,
        sequence: 0,
        previous_digest: None,
    }
}

#[test]
fn measured_stream_round_trips_with_exact_key_and_header() {
    let original = stream();
    let key = "stream/732fc3a9/00000000-0000-4000-e000-000000000002";
    let row = original.document().unwrap();
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(row.get_str("lease_holder").unwrap(), "");
    assert_eq!(row.get_i64("lease_generation").unwrap(), 0);
    assert_eq!(
        row.get_datetime("lease_until").unwrap(),
        &DateTime::from_millis(0)
    );
    assert_eq!(keys::key(&row), Ok(key));
    assert_eq!(MeasuredStream::read(&row), Ok(original.clone()));
    let body = row.get_document("record").unwrap();
    assert!(body.get_bool("replay_turn").unwrap());
    assert_eq!(
        body.get_str("source_stream").unwrap(),
        original.source_stream.as_str()
    );
}

#[test]
fn measured_stream_keeps_schema_key_and_content_errors_apart() {
    let original = stream();
    let row = original.document().unwrap();
    let mut changed = row.clone();
    changed.insert("document_schema_version", 2_i64);
    changed.insert("_id", "also malformed");
    assert_eq!(
        MeasuredStream::read(&changed),
        Err(MeasuredRecordError::Record)
    );
    changed.insert("document_schema_version", 1_i64);
    assert_eq!(
        MeasuredStream::read(&changed),
        Err(MeasuredRecordError::Unavailable)
    );
    changed.insert("_id", doc! {"measured_usage_v1":original.key(),"extra":0});
    assert_eq!(
        MeasuredStream::read(&changed),
        Err(MeasuredRecordError::Corrupt)
    );
    changed.insert("_id", keys::id(&format!("{}extra", original.key())));
    assert_eq!(
        MeasuredStream::read(&changed),
        Err(MeasuredRecordError::Corrupt)
    );

    let mut stream = original;
    stream.replay_minute = 180;
    assert_eq!(
        MeasuredStream::read(&stream.document().unwrap()),
        Err(MeasuredRecordError::Corrupt)
    );
    stream.replay_minute = 60;
    stream.sequence = 1;
    assert_eq!(
        MeasuredStream::read(&stream.document().unwrap()),
        Err(MeasuredRecordError::Corrupt)
    );
    stream.previous_digest = Some("A".repeat(64));
    assert_eq!(
        MeasuredStream::read(&stream.document().unwrap()),
        Err(MeasuredRecordError::Corrupt)
    );
    stream.previous_digest = Some("a".repeat(64));
    assert_eq!(
        MeasuredStream::read(&stream.document().unwrap()),
        Ok(stream)
    );
}

#[test]
fn measured_uuid_matches_the_frozen_parser() {
    for case in [
        "00000000-0000-4000-0000-000000000001",
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-e000-000000000001",
        "00000000-0000-4000-E000-000000000001",
        "00000000-0000-5000-e000-000000000001",
        "0000000000004000e000000000000001",
        "00000000-0000-4000-e000-00000000000z",
        "00000000x0000-4000-e000-000000000001",
    ] {
        let old = uuid::Uuid::parse_str(case)
            .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == case);
        assert_eq!(records::uuid(case), old, "{case}");
    }
    assert!(records::uuid("00000000-0000-4000-e000-000000000001"));
    assert!(!records::uuid("00000000-0000-5000-e000-000000000001"));
}
