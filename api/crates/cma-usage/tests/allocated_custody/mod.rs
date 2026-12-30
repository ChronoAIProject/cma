use super::usage_compatibility::event;
use cma_usage::{
    sandbox_usage::{SandboxUsage, UsageEventKind},
    usage_export::{
        custody_records::{
            capture_document, new_producer, new_stream, producer_destination,
            producer_forbid_filter, producer_id, read_producer, stream_matches,
        },
        EvidenceError,
    },
};
use mongodb::bson::{doc, Bson};

#[test]
fn allocated_producer_binds_exact_destination_and_fence() {
    const DESTINATION: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    assert!(producer_destination(DESTINATION.as_bytes()));
    assert!(!producer_destination(DESTINATION.to_uppercase().as_bytes()));
    assert!(!producer_destination(&DESTINATION.as_bytes()[..63]));
    let id = producer_id("abc");
    assert_eq!(id, doc! {"usage_transport_namespace": "abc"});
    let mut producer = new_producer("abc", DESTINATION).unwrap();
    assert_eq!(
        producer,
        doc! {
            "_id": &id, "document_schema_version": 1_i64, "destination": DESTINATION,
            "forbidden": false,
        }
    );
    assert_eq!(read_producer(producer.clone(), DESTINATION), Ok(false));
    assert_eq!(
        read_producer(producer.clone(), "different"),
        Err(EvidenceError::Corrupt)
    );
    producer.insert("forbidden", true);
    producer.insert("document_schema_version", 1_i32);
    assert_eq!(read_producer(producer.clone(), DESTINATION), Ok(true));
    producer.insert("document_schema_version", 2_i64);
    assert_eq!(
        read_producer(producer, DESTINATION),
        Err(EvidenceError::Corrupt)
    );
    assert_eq!(
        producer_forbid_filter("abc", DESTINATION),
        doc! {
            "_id": id, "document_schema_version": 1_i64, "destination": DESTINATION,
            "$expr": {"$and": [
                {"$eq": [{"$type": "$_id"}, "object"]},
                {"$eq": [{"$type": "$_id.usage_transport_namespace"}, "string"]},
                {"$in": [{"$type": "$document_schema_version"}, ["int", "long"]]},
                {"$eq": [{"$type": "$destination"}, "string"]},
            ]},
        }
    );
}

#[test]
fn allocated_capture_keeps_incarnation_and_source_gap() {
    let mut source = event();
    source.revision = 1;
    let mut state = SandboxUsage {
        sandbox_id: source.sandbox_id.clone(),
        owner: source.owner.clone(),
        name: "sample".into(),
        status: "paused".into(),
        allocation: source.allocation.clone(),
        created_at: 17,
        tracking_started_at: 59,
        last_observed_at: 121,
        source_seq: 12,
        source_revision: 1,
        revision: 1,
        has_started: true,
        complete_lifecycle: true,
        totals: source.quantity.clone(),
    };
    let stream = new_stream("abc", "fixture-issuer", &state, &source);
    assert_eq!(stream.id, "e030b432-38c2-4652-8548-0a9f5da56ad5");
    assert_eq!(stream.source_epoch, "92af4111-1d88-480b-bb43-893b74df707e");
    assert_eq!(stream.first_revision, 1);
    assert!(stream.complete_lifecycle);
    state.complete_lifecycle = false;
    assert!(!new_stream("abc", "fixture-issuer", &state, &source).complete_lifecycle);
    state.complete_lifecycle = true;

    let fresh = capture_document(&stream, true, &state, &source).unwrap();
    assert_eq!(fresh.get_str("_id").unwrap(), "cma-usage:sbx_metered:1");
    assert_eq!(fresh.get_i64("revision").unwrap(), 1);
    assert_eq!(fresh.get_i64("next_second").unwrap(), 59);
    assert!(!fresh.get_bool("complete").unwrap());
    let record = fresh.get_document("record").unwrap();
    assert_eq!(record.get("previous_revision"), Some(&Bson::Null));
    assert!(!record.get_bool("source_gap").unwrap());

    source.revision = 2;
    source.started_at = 121;
    source.ended_at = 122;
    assert!(!new_stream("abc", "fixture-issuer", &state, &source).complete_lifecycle);
    assert!(stream_matches(&stream, "fixture-issuer", &state, &source));
    assert!(!stream_matches(&stream, "foreign-issuer", &state, &source));
    let following = capture_document(&stream, false, &state, &source).unwrap();
    let record = following.get_document("record").unwrap();
    assert_eq!(record.get_i64("previous_revision").unwrap(), 1);
    assert!(!record.get_bool("source_gap").unwrap());

    source.started_at = 120;
    assert!(!stream_matches(&stream, "fixture-issuer", &state, &source));
    source.started_at = 121;
    source.kind = UsageEventKind::Baseline;
    let baseline = capture_document(&stream, false, &state, &source).unwrap();
    assert!(baseline
        .get_document("record")
        .unwrap()
        .get_bool("source_gap")
        .unwrap());
}
