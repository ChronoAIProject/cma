use cma_usage::sandbox_usage_evidence::{MeasuredMetric, MeasuredMinute, MeasuredQuality};
use cma_usage::usage_export::{
    measured::{keys, payload, records::MeasuredStream, MeasuredFormatError},
    records::ResourceSnapshot,
    EvidenceError,
};
use mongodb::bson::{doc, DateTime};
use serde_json::json;

fn stream() -> MeasuredStream {
    MeasuredStream {
        id: "00000000-0000-4000-f000-000000000001".into(),
        source_stream: "00000000-0000-4000-0000-000000000002".into(),
        source_epoch: "00000000-0000-4000-8000-000000000003".into(),
        namespace: "s/é".into(),
        owner: "subject".into(),
        owner_issuer: "issuer".into(),
        sandbox_id: "sandbox".into(),
        capture_start: 120,
        tracking_started_at: 61,
        next_minute: 240,
        replay_minute: 180,
        sequence: 0,
        previous_digest: None,
        replay_turn: false,
    }
}

#[test]
fn measured_inventory_bounds_use_typed_bson_ids() {
    let prefix = keys::prefix("stream", "s/é");
    assert_eq!(prefix, "stream/732fc3a9/");
    assert_eq!(
        keys::page(&prefix, None),
        Ok(doc! { "_id": {
            "$lt": { "measured_usage_v1": "stream/732fc3a90" },
            "$gte": { "measured_usage_v1": "stream/732fc3a9/" },
        }})
    );
    assert_eq!(
        keys::page(&prefix, Some("stream/732fc3a9/source")),
        Ok(doc! { "_id": {
            "$lt": { "measured_usage_v1": "stream/732fc3a90" },
            "$gt": { "measured_usage_v1": "stream/732fc3a9/source" },
        }})
    );
    for (prefix, cursor) in [
        ("stream/é/", None),
        ("stream/732fc3a9", None),
        ("stream/732fc3a9/", Some("stream/foreign/source")),
    ] {
        assert_eq!(
            keys::page(prefix, cursor),
            Err(MeasuredFormatError::Corrupt)
        );
    }
    assert_eq!(keys::key(&doc! {}), Err(MeasuredFormatError::Unavailable));
    assert_eq!(
        keys::key(&doc! { "_id": {} }),
        Err(MeasuredFormatError::Corrupt)
    );
    assert_eq!(
        keys::key(&doc! { "_id": {"foreign": "source"} }),
        Err(MeasuredFormatError::Unavailable)
    );
}

#[test]
fn measured_stream_preserves_record_and_replay_bounds() {
    let stream = stream();
    let stored = stream.document().unwrap();
    assert_eq!(
        stored.get_document("_id").unwrap(),
        &doc! {
            "measured_usage_v1": "stream/732fc3a9/00000000-0000-4000-0000-000000000002"
        }
    );
    assert_eq!(stored.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(stored.get_str("lease_holder").unwrap(), "");
    assert_eq!(stored.get_i64("lease_generation").unwrap(), 0);
    assert_eq!(
        stored.get_datetime("lease_until").unwrap(),
        &DateTime::from_millis(0)
    );
    assert_eq!(MeasuredStream::read(&stored), Ok(stream.clone()));

    let mut wrong_key = stored.clone();
    wrong_key.insert("_id", keys::id("stream/foreign"));
    assert_eq!(
        MeasuredStream::read(&wrong_key),
        Err(MeasuredFormatError::Corrupt)
    );
    let mut missing_key = stored.clone();
    missing_key.remove("_id");
    assert_eq!(
        MeasuredStream::read(&missing_key),
        Err(MeasuredFormatError::Unavailable)
    );
    let mut wrong_schema = stored;
    wrong_schema.insert("document_schema_version", 2_i64);
    assert_eq!(
        MeasuredStream::read(&wrong_schema),
        Err(MeasuredFormatError::Record(EvidenceError::Corrupt))
    );

    for invalid in [
        MeasuredStream {
            replay_minute: 241,
            ..stream.clone()
        },
        MeasuredStream {
            replay_minute: 60,
            ..stream.clone()
        },
        MeasuredStream {
            sequence: 1,
            ..stream.clone()
        },
        MeasuredStream {
            sequence: 1,
            previous_digest: Some("A".repeat(64)),
            ..stream.clone()
        },
    ] {
        assert_eq!(
            MeasuredStream::read(&invalid.document().unwrap()),
            Err(MeasuredFormatError::Corrupt)
        );
    }
    let next = MeasuredStream {
        sequence: 1,
        previous_digest: Some("a".repeat(64)),
        ..stream
    };
    assert_eq!(MeasuredStream::read(&next.document().unwrap()), Ok(next));
}

#[test]
fn measured_event_preserves_payload_and_time_bounds() {
    let mut stream = stream();
    assert_eq!(
        payload::event(&stream, 120, "event", "source", 179),
        Err(MeasuredFormatError::Corrupt)
    );
    let event = payload::event(&stream, 120, "event", "source", 181).unwrap();
    assert_eq!(
        event,
        json!({
            "schema_version": 1, "producer_namespace": "s/é", "stream_id": stream.id,
            "event_id": "event", "sequence": "1", "previous_event_digest": null,
            "owner_ref": {"issuer": "issuer", "subject": "subject", "kind": "unresolved"},
            "sandbox_id": "sandbox", "source_epoch": stream.source_epoch, "basis": "measured",
            "metric_definition_version": "measured-v1", "algorithm_version": "binding-integral-half-even-v1",
            "source_refs": [{"kind": "measured_manifest", "id": "source", "revision": "1", "part": "0"}],
            "source_digest": "source", "observed_at_ms": "180000", "source_cutoff_ms": "180000",
            "produced_at_ms": "181000"
        })
    );
    assert_eq!(
        payload::open(event, &stream)["opening"],
        json!({
            "first_source": {"kind": "measured_manifest", "id": "source", "revision": "1", "part": "0"},
            "capture_start_ms": "120000", "tracking_started_at_ms": "61000", "complete_lifecycle": false,
            "historical_missing_ranges": [{"start_ms": "61000", "end_ms": "120000"}]
        })
    );
    stream.sequence = i64::MAX as u64;
    assert_eq!(
        payload::event(&stream, 120, "event", "source", 180),
        Err(MeasuredFormatError::Corrupt)
    );

    let metric = |quantity: Option<&str>| MeasuredMetric {
        quantity: quantity.map(str::to_owned),
        covered_binding_ms: "0".into(),
        expected_binding_ms: "60000".into(),
        quality: MeasuredQuality::Missing,
        missing_reason: Some("missing_source".into()),
    };
    let row = payload::fact(
        &MeasuredMinute {
            bucket_start: 120,
            compute_uptime_ms: 4000,
            retained_home_ms: 8000,
            metrics: [metric(None), metric(Some("18")), metric(Some("9"))],
        },
        &ResourceSnapshot::default(),
        "fact",
        7,
    );
    assert_eq!(row["evidence_revision"], "7");
    assert_eq!(row["start_ms"], "120000");
    assert_eq!(row["end_ms"], "180000");
    assert_eq!(
        row["quantities"],
        json!({
            "sandbox_cpu_core_nanoseconds_v1": null,
            "sandbox_memory_working_set_byte_milliseconds_v1": "18",
            "sandbox_disk_used_byte_milliseconds_v1": "9"
        })
    );
    assert_eq!(
        row["coverage"]["cpu"],
        json!({
            "covered_binding_ms": "0", "expected_binding_ms": "60000",
            "quality": "missing", "missing_reason": "missing_source"
        })
    );
}
