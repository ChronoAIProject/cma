//! The retained allocated usage wire records.

use crate::{
    allocated_payload_rules::{
        billing_uuid_value, payload_bindings, payload_fact_count, payload_fact_order,
        payload_id_inputs, payload_millis, payload_missing_range, payload_sequence,
        PayloadResourceFields,
    },
    allocated_stream_records::{hash, Captured, Stream},
    sandbox_usage_evidence::MinuteFact,
};
use cma_types::operation_keys::DeterministicKeyTree;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocatedPayloadError {
    Corrupt,
    BindingMissing,
}

// formal: core — Build the existing Types key and render its proved billing UUID bits. | allocated_payload_rules::billing_uuid_value
pub fn billing_id(identity: &DeterministicKeyTree, action: &str, coordinate: &str) -> String {
    let key = identity.provider_mutation_key(&format!("billing/{action}"), coordinate, 0);
    // Existing readers require the version-4 UUID representation. Take the
    // bytes from the derived key and set the version and variant for that wire format.
    let key_prefix = u128::from_str_radix(&key.as_str()[..32], 16)
        .expect("a derived operation key is lowercase hexadecimal");
    uuid::Uuid::from_u128(billing_uuid_value(key_prefix)).to_string()
}

// formal: core — Render only a signed-range wire millisecond value. | allocated_payload_rules::payload_millis
fn ms(seconds: u64) -> Result<String, AllocatedPayloadError> {
    payload_millis(seconds)
        .map(|value| value.to_string())
        .ok_or(AllocatedPayloadError::Corrupt)
}

pub struct Ids {
    pub opening: String,
    pub usage: String,
    pub facts: Vec<String>,
}

impl Ids {
    // formal: core — Use the actual opening and source coordinates to derive the stable billing keys. | allocated_payload_rules::payload_id_inputs
    pub fn for_window(
        stream: &Stream,
        capture: &Captured,
        part: u64,
        facts: &[MinuteFact],
    ) -> Self {
        let transaction = capture.source.transaction_id();
        let coordinates = payload_id_inputs(
            &stream.id,
            &stream.source_epoch,
            stream.first_revision,
            &transaction,
            capture.source.revision,
        );
        let (resource, epoch, first_revision) = coordinates.opening;
        let opening = DeterministicKeyTree::new(resource, epoch, first_revision);
        let (resource, transaction, source_revision) = coordinates.usage;
        let window = DeterministicKeyTree::new(resource, transaction, source_revision);
        Self {
            opening: billing_id(&opening, "allocated-opening", ""),
            usage: billing_id(&window, "allocated-usage", &part.to_string()),
            facts: facts
                .iter()
                .map(|fact| billing_id(&window, "allocated-fact", &fact.part.to_string()))
                .collect(),
        }
    }
}

// formal: core — Construct the original header after the observed time and sequence rule admits it. | allocated_payload_rules::payload_sequence
fn header(
    stream: &Stream,
    capture: &Captured,
    id: &str,
    part: u64,
    now: u64,
) -> Result<Value, AllocatedPayloadError> {
    let source = &capture.source;
    let cutoff = source.ended_at;
    let sequence =
        payload_sequence(stream.sequence, cutoff, now).ok_or(AllocatedPayloadError::Corrupt)?;
    Ok(json!({
        "schema_version":1,"producer_namespace":stream.namespace,
        "stream_id":stream.id,"event_id":id,"sequence":sequence.to_string(),
        "previous_event_digest":stream.previous_digest,
        "owner_ref":{"issuer":stream.owner_issuer,"subject":stream.owner,"kind":"unresolved"},
        "sandbox_id":stream.sandbox_id,"source_epoch":stream.source_epoch,"basis":"allocated",
        "metric_definition_version":"allocated-v1","algorithm_version":"lifecycle-minute-split-v1",
        "source_refs":[{"kind":"lifecycle","id":source.transaction_id(),
            "revision":source.revision.to_string(),"part":part.to_string()}],
        "source_digest":hash(&serde_json::to_vec(capture).map_err(|_| AllocatedPayloadError::Corrupt)?),
        "observed_at_ms":ms(cutoff)?,"source_cutoff_ms":ms(cutoff)?,"produced_at_ms":ms(now)?,
    }))
}

// formal: core — Render the original opening with the exact historical missing interval if present. | allocated_payload_rules::payload_missing_range
pub fn opening(
    stream: &Stream,
    capture: &Captured,
    id: &str,
    now: u64,
) -> Result<Value, AllocatedPayloadError> {
    let mut event = header(stream, capture, id, 0, now)?;
    let ranges = match payload_missing_range(stream.tracking_started_at, stream.capture_start) {
        Some((start, end)) => vec![json!({"start_ms":ms(start)?,"end_ms":ms(end)?})],
        None => vec![],
    };
    event["kind"] = "stream_open".into();
    event["opening"] = json!({"first_source":event["source_refs"][0],
        "capture_start_ms":ms(stream.capture_start)?,"tracking_started_at_ms":ms(stream.tracking_started_at)?,
        "complete_lifecycle":stream.complete_lifecycle,"historical_missing_ranges":ranges});
    Ok(event)
}

// formal: core — Render the paired facts and order them by their actual wire IDs. | allocated_payload_rules::payload_fact_order
pub fn usage(
    stream: &Stream,
    capture: &Captured,
    facts: &[MinuteFact],
    ids: &Ids,
    part: u64,
    now: u64,
) -> Result<Value, AllocatedPayloadError> {
    let mut event = header(stream, capture, &ids.usage, part, now)?;
    let count = payload_fact_count(facts.len(), ids.facts.len());
    let mut values = Vec::with_capacity(count);
    for index in 0..count {
        let id = &ids.facts[index];
        values.push((id, fact_value(capture, &facts[index], id)?));
    }
    values.sort_by(|left, right| payload_fact_order(left.0.as_bytes(), right.0.as_bytes()));
    event["kind"] = "usage".into();
    event["facts"] = Value::Array(values.into_iter().map(|(_, value)| value).collect());
    Ok(event)
}

// formal: core — Report only the complete runtime and Home pairs supplied by the original capture. | allocated_payload_rules::payload_bindings
pub fn fact_value(
    capture: &Captured,
    fact: &MinuteFact,
    id: &str,
) -> Result<Value, AllocatedPayloadError> {
    let resource = &capture.resource;
    let allocation = &capture.source.allocation;
    let bindings = payload_bindings(
        allocation.running,
        allocation.disk_gib,
        &PayloadResourceFields {
            runtime_id: resource.runtime_id.as_deref(),
            runtime_generation: resource.runtime_generation,
            home_id: resource.home_id.as_deref(),
            home_generation: resource.home_generation.as_deref(),
        },
    )
    .ok_or(AllocatedPayloadError::BindingMissing)?;
    let runtime_binding = bindings.runtime;
    let home_binding = bindings.home;
    let coverage = |seconds| -> Result<Value, AllocatedPayloadError> {
        Ok(
            json!({"covered_binding_ms":ms(seconds)?,"expected_binding_ms":ms(seconds)?,
            "quality":"observed","missing_reason":null}),
        )
    };
    Ok(
        json!({"fact_id":id,"evidence_revision":"1","bucket_start_ms":ms(fact.bucket_start)?,
        "start_ms":ms(fact.started_at)?,"end_ms":ms(fact.ended_at)?,
        "resource":{"runtime_id":runtime_binding.map(|(id, _)|id),
            "runtime_generation":runtime_binding.map(|(_, generation)|generation.to_string()),
            "home_id":home_binding.map(|(id, _)|id),
            "home_generation":home_binding.map(|(_, generation)|generation)},
        "allocation":{"cpu_millis":allocation.cpu_millis.to_string(),
            "memory_mib":allocation.memory_mib.to_string(),"disk_gib":allocation.disk_gib.to_string()},
        "quantities":{"sandbox_cpu_millis_seconds":fact.quantity.cpu_millis_seconds.to_string(),
            "sandbox_memory_mib_seconds":fact.quantity.memory_mib_seconds.to_string(),
            "sandbox_disk_gib_seconds":fact.quantity.disk_gib_seconds.to_string()},
        "audit_time":{"compute_uptime_ms":ms(fact.quantity.uptime_seconds)?,"retained_home_ms":ms(fact.retained_home_seconds)?},
        "coverage":{"cpu":coverage(fact.quantity.uptime_seconds)?,"memory":coverage(fact.quantity.uptime_seconds)?,
            "disk":coverage(fact.retained_home_seconds)?}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn billing_ids_preserve_wire_format_and_distinguish_effects() {
        let admitted = DeterministicKeyTree::new("fixture-resource", "fixture-operation", 1);
        let opening = billing_id(&admitted, "opening", "0");
        let uuid = uuid::Uuid::parse_str(&opening).unwrap();
        assert_eq!(uuid.get_version_num(), 4);
        assert_eq!(uuid.get_variant(), uuid::Variant::RFC4122);
        assert_eq!(uuid.to_string(), opening);
        assert_eq!(billing_id(&admitted, "opening", "0"), opening);
        assert_ne!(billing_id(&admitted, "usage", "0"), opening);
        assert_ne!(billing_id(&admitted, "opening", "1"), opening);
        let successor = DeterministicKeyTree::new("fixture-resource", "fixture-operation", 2);
        assert_ne!(billing_id(&successor, "opening", "0"), opening);
    }
}
