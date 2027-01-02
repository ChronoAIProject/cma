use cma_usage::{
    measured_export_payload::{event, fact, open, MeasuredEventStream, MeasuredResource},
    sandbox_usage_evidence::{MeasuredMetric, MeasuredMinute, MeasuredQuality},
};
use serde_json::{json, Value};

#[test]
fn measured_fact_keeps_wire_values_and_metric_slots() {
    let minute = MeasuredMinute {
        bucket_start: 120,
        compute_uptime_ms: 55_000,
        retained_home_ms: 60_000,
        metrics: [
            MeasuredMetric {
                quantity: Some("101".into()),
                covered_binding_ms: "55000".into(),
                expected_binding_ms: "55000".into(),
                quality: MeasuredQuality::Observed,
                missing_reason: None,
            },
            MeasuredMetric {
                quantity: None,
                covered_binding_ms: "0".into(),
                expected_binding_ms: "55000".into(),
                quality: MeasuredQuality::Missing,
                missing_reason: Some("fixture_gap".into()),
            },
            MeasuredMetric {
                quantity: Some("303".into()),
                covered_binding_ms: "60000".into(),
                expected_binding_ms: "60000".into(),
                quality: MeasuredQuality::Observed,
                missing_reason: None,
            },
        ],
    };
    let resource = MeasuredResource {
        runtime_id: Some("runtime-example"),
        runtime_generation: Some(7),
        home_id: Some("home-example"),
        home_generation: Some("home-generation-example"),
    };
    assert_eq!(
        fact(&minute, resource, "fact-example", 8),
        json!({
            "fact_id": "fact-example",
            "evidence_revision": "8",
            "bucket_start_ms": "120000",
            "start_ms": "120000",
            "end_ms": "180000",
            "resource": {
                "runtime_id": "runtime-example",
                "runtime_generation": "7",
                "home_id": "home-example",
                "home_generation": "home-generation-example",
            },
            "allocation": null,
            "quantities": {
                "sandbox_cpu_core_nanoseconds_v1": "101",
                "sandbox_memory_working_set_byte_milliseconds_v1": null,
                "sandbox_disk_used_byte_milliseconds_v1": "303",
            },
            "audit_time": {"compute_uptime_ms": "55000", "retained_home_ms": "60000"},
            "coverage": {
                "cpu": {"covered_binding_ms": "55000", "expected_binding_ms": "55000", "quality": "observed", "missing_reason": null},
                "memory": {"covered_binding_ms": "0", "expected_binding_ms": "55000", "quality": "missing", "missing_reason": "fixture_gap"},
                "disk": {"covered_binding_ms": "60000", "expected_binding_ms": "60000", "quality": "observed", "missing_reason": null},
            },
        }),
    );
}

#[test]
fn measured_event_refuses_early_or_exhausted_sequence() {
    let stream = |sequence| MeasuredEventStream {
        namespace: "namespace-example",
        id: "stream-example",
        sequence,
        previous_digest: Some("previous-digest-example"),
        owner_issuer: "issuer-example",
        owner: "owner-example",
        sandbox_id: "sandbox-example",
        source_epoch: "epoch-example",
    };
    let last = i64::MAX as u64 - 1;
    assert!(event(stream(last), 120, "event-example", "digest-example", 179).is_none());
    assert!(event(
        stream(last + 1),
        120,
        "event-example",
        "digest-example",
        180
    )
    .is_none());
    assert_eq!(
        event(stream(last), 120, "event-example", "digest-example", 180),
        Some(json!({
            "schema_version": 1,
            "producer_namespace": "namespace-example",
            "stream_id": "stream-example",
            "event_id": "event-example",
            "sequence": "9223372036854775807",
            "previous_event_digest": "previous-digest-example",
            "owner_ref": {"issuer": "issuer-example", "subject": "owner-example", "kind": "unresolved"},
            "sandbox_id": "sandbox-example",
            "source_epoch": "epoch-example",
            "basis": "measured",
            "metric_definition_version": "measured-v1",
            "algorithm_version": "binding-integral-half-even-v1",
            "source_refs": [{"kind": "measured_manifest", "id": "digest-example", "revision": "1", "part": "0"}],
            "source_digest": "digest-example",
            "observed_at_ms": "180000",
            "source_cutoff_ms": "180000",
            "produced_at_ms": "180000",
        })),
    );
    let later = event(stream(0), 120, "event-example", "digest-example", 181).unwrap();
    assert_eq!(later["sequence"], "1");
    assert_eq!(later["observed_at_ms"], "180000");
    assert_eq!(later["produced_at_ms"], "181000");
}

#[test]
fn measured_open_retains_its_source_and_exact_history_gap() {
    let source =
        json!({"kind": "measured_manifest", "id": "digest-example", "revision": "1", "part": "0"});
    let event = json!({"source_refs": [source], "event_id": "event-example"});
    let gap = open(event.clone(), 120, 180);
    assert_eq!(
        gap,
        json!({
            "kind": "stream_open",
            "event_id": "event-example",
            "source_refs": [source],
            "opening": {
                "first_source": source,
                "capture_start_ms": "180000",
                "tracking_started_at_ms": "120000",
                "complete_lifecycle": false,
                "historical_missing_ranges": [{"start_ms": "120000", "end_ms": "180000"}],
            },
        }),
    );
    for tracking in [180, 181] {
        let opened = open(event.clone(), tracking, 180);
        assert_eq!(
            opened["opening"]["historical_missing_ranges"],
            Value::Array(vec![])
        );
        assert_eq!(opened["opening"]["first_source"], source);
    }
}
