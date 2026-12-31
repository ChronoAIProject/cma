use crate::measured_payload_rules::{
    payload_event_cutoff, payload_event_sequence, payload_fact_end, payload_historical_gap,
    payload_metric_order, payload_milliseconds,
};
use crate::sandbox_usage_evidence::{MeasuredMetric, MeasuredMinute};
use serde_json::{json, Value};

pub struct MeasuredResource<'a> {
    pub runtime_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub home_id: Option<&'a str>,
    pub home_generation: Option<&'a str>,
}

pub struct MeasuredEventStream<'a> {
    pub namespace: &'a str,
    pub id: &'a str,
    pub sequence: u64,
    pub previous_digest: Option<&'a str>,
    pub owner_issuer: &'a str,
    pub owner: &'a str,
    pub sandbox_id: &'a str,
    pub source_epoch: &'a str,
}

// formal: core — Use the proved CPU, RAM and disk order and encode their original facts. | measured_payload_rules::payload_metric_order
pub fn fact(
    value: &MeasuredMinute,
    resource: MeasuredResource<'_>,
    id: &str,
    revision: u64,
) -> Value {
    let (cpu, memory, disk) = payload_metric_order(&value.metrics);
    let coverage = |metric: &MeasuredMetric| {
        json!({
            "covered_binding_ms": metric.covered_binding_ms,
            "expected_binding_ms": metric.expected_binding_ms,
            "quality": metric.quality,
            "missing_reason": metric.missing_reason,
        })
    };
    let start = wire_milliseconds(value.bucket_start);
    let end = payload_fact_end(start).unwrap_or_else(|| start + 60_000);
    json!({
        "fact_id": id,
        "evidence_revision": revision.to_string(),
        "bucket_start_ms": start.to_string(),
        "start_ms": start.to_string(),
        "end_ms": end.to_string(),
        "resource": {
            "runtime_id": resource.runtime_id,
            "runtime_generation": resource.runtime_generation.map(|value| value.to_string()),
            "home_id": resource.home_id,
            "home_generation": resource.home_generation,
        },
        "allocation": null,
        "quantities": {
            "sandbox_cpu_core_nanoseconds_v1": cpu.quantity,
            "sandbox_memory_working_set_byte_milliseconds_v1": memory.quantity,
            "sandbox_disk_used_byte_milliseconds_v1": disk.quantity,
        },
        "audit_time": {
            "compute_uptime_ms": value.compute_uptime_ms.to_string(),
            "retained_home_ms": value.retained_home_ms.to_string(),
        },
        "coverage": { "cpu": coverage(cpu), "memory": coverage(memory), "disk": coverage(disk) },
    })
}

// formal: core — Encode the original measured event after verifying the cutoff and signed sequence. | measured_payload_rules::payload_event_sequence
pub fn event(
    stream: MeasuredEventStream<'_>,
    minute: u64,
    event_id: &str,
    digest: &str,
    now: u64,
) -> Option<Value> {
    let cutoff = payload_event_cutoff(minute).unwrap_or_else(|| minute + 60);
    let next = payload_event_sequence(now, cutoff, stream.sequence)?;
    let observed = wire_milliseconds(cutoff).to_string();
    Some(json!({
        "schema_version": 1,
        "producer_namespace": stream.namespace,
        "stream_id": stream.id,
        "event_id": event_id,
        "sequence": next.to_string(),
        "previous_event_digest": stream.previous_digest,
        "owner_ref": {"issuer": stream.owner_issuer, "subject": stream.owner, "kind": "unresolved"},
        "sandbox_id": stream.sandbox_id,
        "source_epoch": stream.source_epoch,
        "basis": "measured",
        "metric_definition_version": "measured-v1",
        "algorithm_version": "binding-integral-half-even-v1",
        "source_refs": [{"kind": "measured_manifest", "id": digest, "revision": "1", "part": "0"}],
        "source_digest": digest,
        "observed_at_ms": observed,
        "source_cutoff_ms": observed,
        "produced_at_ms": wire_milliseconds(now).to_string(),
    }))
}

// formal: core — Encode the proved historical gap with its retained source. | measured_payload_rules::payload_historical_gap
pub fn open(mut event: Value, tracking: u64, capture: u64) -> Value {
    let ranges: Vec<_> = payload_historical_gap(tracking, capture)
        .into_iter()
        .map(|(start, end)| {
            json!({"start_ms": wire_milliseconds(start).to_string(), "end_ms": wire_milliseconds(end).to_string()})
        })
        .collect();
    event["kind"] = "stream_open".into();
    event["opening"] = json!({
        "first_source": event["source_refs"][0],
        "capture_start_ms": wire_milliseconds(capture).to_string(),
        "tracking_started_at_ms": wire_milliseconds(tracking).to_string(),
        "complete_lifecycle": false,
        "historical_missing_ranges": ranges,
    });
    event
}

// formal: core — Apply the checked seconds-to-milliseconds conversion with the original overflow behavior. | measured_payload_rules::payload_milliseconds
fn wire_milliseconds(seconds: u64) -> u64 {
    payload_milliseconds(seconds).unwrap_or_else(|| seconds * 1000)
}
