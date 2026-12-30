use cma_usage::usage_export::{
    allocated_projection::{decide_projection, prepare_append, read_capture, ProjectionStep},
    records::{encode, hash, Captured, ResourceSnapshot, Stream},
    EvidenceError,
};
use mongodb::bson::{doc, Bson};
use serde_json::json;

fn capture() -> Captured {
    Captured {
        stream_id: "stream".into(),
        source: super::event(),
        previous_revision: Some(8),
        source_gap: false,
        tracking_started_at: 59,
        complete_lifecycle: false,
        resource: ResourceSnapshot {
            runtime_id: Some("runtime".into()),
            runtime_generation: Some(7),
            home_id: Some("home".into()),
            home_generation: Some("volume-3".into()),
        },
    }
}

fn stream() -> Stream {
    Stream {
        id: "stream".into(),
        source_epoch: "epoch".into(),
        namespace: "fixture".into(),
        owner: "owner-metered".into(),
        owner_issuer: "issuer".into(),
        sandbox_id: "sbx_metered".into(),
        created_at: 59,
        tracking_started_at: 59,
        capture_start: 59,
        first_revision: 8,
        last_revision: 9,
        last_ended_at: 121,
        complete_lifecycle: false,
        sequence: 4,
        previous_digest: Some("retained".into()),
        projected_revision: Some(8),
        resource: ResourceSnapshot::default(),
    }
}

#[test]
fn allocated_capture_requires_exact_retained_index() {
    let mut capture = capture();
    let row = |capture: &Captured| {
        doc! {
            "_id":capture.source.transaction_id(),
            "document_schema_version":1_i64,
            "record":encode(capture).unwrap(),
            "owner":"owner-metered",
            "sandbox_id":"sbx_metered",
            "stream_id":"stream",
            "revision":9_i64,
            "source_digest":hash(&serde_json::to_vec(capture).unwrap()),
        }
    };
    let retained = row(&capture);
    assert_eq!(read_capture(&retained), Ok(capture.clone()));
    for key in [
        "_id",
        "owner",
        "sandbox_id",
        "stream_id",
        "revision",
        "source_digest",
    ] {
        let mut invalid = retained.clone();
        invalid.remove(key);
        assert_eq!(read_capture(&invalid), Err(EvidenceError::Corrupt), "{key}");
    }
    let mut invalid = retained.clone();
    invalid.insert("revision", Bson::Int32(9));
    assert_eq!(read_capture(&invalid), Err(EvidenceError::Corrupt));

    capture.source.revision = i64::MAX as u64;
    let mut exact = row(&capture);
    exact.insert("revision", i64::MAX);
    assert_eq!(read_capture(&exact), Ok(capture));
}

#[test]
fn allocated_projection_keeps_custody_and_hold_order() {
    let mut capture = capture();
    let mut stream = stream();
    assert_eq!(
        decide_projection(&stream, &capture),
        Ok(ProjectionStep::Project)
    );

    stream.projected_revision = Some(7);
    capture.resource.runtime_generation = None;
    capture.source_gap = true;
    stream.last_revision = 8;
    assert_eq!(
        decide_projection(&stream, &capture),
        Err(EvidenceError::Corrupt)
    );
    stream.last_revision = 9;
    assert_eq!(
        decide_projection(&stream, &capture),
        Ok(ProjectionStep::Hold("source_gap"))
    );

    capture.source_gap = false;
    assert_eq!(
        decide_projection(&stream, &capture),
        Ok(ProjectionStep::Hold("binding_missing"))
    );
    capture.source.ended_at = capture.source.started_at;
    assert_eq!(
        decide_projection(&stream, &capture),
        Ok(ProjectionStep::Wait)
    );
    stream.projected_revision = Some(8);
    assert_eq!(
        decide_projection(&stream, &capture),
        Ok(ProjectionStep::Project)
    );
    stream.owner = "other".into();
    assert_eq!(
        decide_projection(&stream, &capture),
        Err(EvidenceError::Corrupt)
    );
}

#[test]
fn allocated_append_preserves_canonical_outbox_bytes() {
    let mut stream = stream();
    let capture = capture();
    let event = json!({"z":1, "event_id":"event"});
    let append = prepare_append(&stream, &capture, -1, &event).unwrap();
    let bytes = br#"{"event_id":"event","z":1}"#;
    assert_eq!(
        append.document.get_binary_generic("payload").unwrap(),
        bytes
    );
    assert_eq!(append.digest, hash(bytes));
    assert_eq!(append.sequence, 5);
    let mut stored = append.document;
    stored.remove("payload");
    assert_eq!(
        stored,
        doc! {
            "_id":"event",
            "document_schema_version":1_i64,
            "stream_id":"stream",
            "owner":"owner-metered",
            "sandbox_id":"sbx_metered",
            "sequence":5_i64,
            "source_id":"cma-usage:sbx_metered:9",
            "part":-1_i64,
            "digest":hash(bytes),
            "charge_disposition":"nonbillable_shadow",
        }
    );

    let mut event = json!({"event_id":""});
    let overhead = br#"{"event_id":""}"#.len();
    event["event_id"] = "a".repeat(512 * 1024 - overhead).into();
    assert!(prepare_append(&stream, &capture, 0, &event).is_ok());
    event["event_id"] = "a".repeat(512 * 1024 + 1 - overhead).into();
    assert!(matches!(
        prepare_append(&stream, &capture, 0, &event),
        Err(EvidenceError::Corrupt)
    ));
    stream.sequence = i64::MAX as u64;
    assert!(matches!(
        prepare_append(&stream, &capture, 0, &json!({"event_id":"event"})),
        Err(EvidenceError::Corrupt)
    ));
    assert_eq!(stream.previous_digest.as_deref(), Some("retained"));
}
