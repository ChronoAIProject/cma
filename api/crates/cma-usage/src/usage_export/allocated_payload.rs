use super::{
    contract::{allocated_binding, allocated_header, evidence_millis, historical_gap},
    identifier::{key_scopes, key_target, AllocatedIdKind},
    records::{self, Captured, Stream},
    EvidenceError,
};
use crate::sandbox_usage_evidence::MinuteFact;
use cma_types::operation_keys::DeterministicKeyTree;
use serde_json::{json, Value};

// formal: no decision — Project the existing derived key to the wire UUID with the UUID builder.
pub fn billing_id(identity: &DeterministicKeyTree, action: &str, coordinate: &str) -> String {
    let key = identity.provider_mutation_key(&format!("billing/{action}"), coordinate, 0);
    // Existing readers require the version-4 UUID representation. Take the
    // bytes from the derived key and set the version and variant for that wire format.
    let key_prefix = u128::from_str_radix(&key.as_str()[..32], 16)
        .expect("a derived operation key is lowercase hexadecimal");
    uuid::Builder::from_bytes(key_prefix.to_be_bytes())
        .with_version(uuid::Version::Random)
        .with_variant(uuid::Variant::RFC4122)
        .into_uuid()
        .to_string()
}

// formal: core — Format the selected part and pass the selected label to the UUID encoder. | usage_export::identifier::key_target
fn allocated_id(identity: &DeterministicKeyTree, kind: AllocatedIdKind) -> String {
    let (label, part) = key_target(kind);
    let coordinate = part.map(|part| part.to_string()).unwrap_or_default();
    billing_id(identity, label, &coordinate)
}

// formal: core — Format the checked evidence_millis result as a decimal string. | allocated_payload_keeps_custody_and_signed_fields
fn ms(seconds: u64) -> Result<String, EvidenceError> {
    Ok(evidence_millis(seconds)?.to_string())
}

pub struct Ids {
    pub opening: String,
    pub usage: String,
    pub facts: Vec<String>,
}

impl Ids {
    // formal: core — Pass the proved scope and target projections through the deterministic key and UUID codecs. | allocated_payload_keeps_custody_and_signed_fields
    pub fn for_window(
        stream: &Stream,
        capture: &Captured,
        part: u64,
        facts: &[MinuteFact],
    ) -> Self {
        let transaction = capture.source.transaction_id();
        let (opening, window) = key_scopes(
            &stream.id,
            &stream.source_epoch,
            stream.first_revision,
            &transaction,
            capture.source.revision,
        );
        let opening =
            DeterministicKeyTree::new(opening.resource_id, opening.operation_id, opening.revision);
        let window =
            DeterministicKeyTree::new(window.resource_id, window.operation_id, window.revision);
        Self {
            opening: allocated_id(&opening, AllocatedIdKind::Opening),
            usage: allocated_id(&window, AllocatedIdKind::Usage(part)),
            facts: facts
                .iter()
                .map(|fact| allocated_id(&window, AllocatedIdKind::Fact(fact.part)))
                .collect(),
        }
    }
}

// formal: open — allocated_header proves sequence and timestamp projection. Serde JSON assembles the envelope. | allocated_payload_keeps_custody_and_signed_fields
fn header(
    stream: &Stream,
    capture: &Captured,
    id: &str,
    part: u64,
    now: u64,
) -> Result<Value, EvidenceError> {
    let source = &capture.source;
    let (sequence, observed_ms, produced_ms) =
        allocated_header(stream.sequence, source.ended_at, now)?;
    Ok(json!({
        "schema_version":1,"producer_namespace":stream.namespace,
        "stream_id":stream.id,"event_id":id,"sequence":sequence.to_string(),
        "previous_event_digest":stream.previous_digest,
        "owner_ref":{"issuer":stream.owner_issuer,"subject":stream.owner,"kind":"unresolved"},
        "sandbox_id":stream.sandbox_id,"source_epoch":stream.source_epoch,"basis":"allocated",
        "metric_definition_version":"allocated-v1","algorithm_version":"lifecycle-minute-split-v1",
        "source_refs":[{"kind":"lifecycle","id":source.transaction_id(),
            "revision":source.revision.to_string(),"part":part.to_string()}],
        "source_digest":records::hash(&serde_json::to_vec(capture).map_err(|_| EvidenceError::Corrupt)?),
        "observed_at_ms":observed_ms.to_string(),"source_cutoff_ms":observed_ms.to_string(),"produced_at_ms":produced_ms.to_string(),
    }))
}

// formal: open — historical_gap selects the exact missing history range. Serde JSON assembles the opening record. | allocated_payload_keeps_custody_and_signed_fields
pub fn opening(
    stream: &Stream,
    capture: &Captured,
    id: &str,
    now: u64,
) -> Result<Value, EvidenceError> {
    let mut event = header(stream, capture, id, 0, now)?;
    let ranges = match historical_gap(stream.tracking_started_at, stream.capture_start) {
        Some((start, end)) => vec![json!({"start_ms":ms(start)?,"end_ms":ms(end)?})],
        None => vec![],
    };
    event["kind"] = "stream_open".into();
    event["opening"] = json!({"first_source":event["source_refs"][0],
        "capture_start_ms":ms(stream.capture_start)?,"tracking_started_at_ms":ms(stream.tracking_started_at)?,
        "complete_lifecycle":stream.complete_lifecycle,"historical_missing_ranges":ranges});
    Ok(event)
}

// formal: open — The serde_json envelope needs a contract for usage field order and fact selection. | allocated_payload_keeps_custody_and_signed_fields
pub fn usage(
    stream: &Stream,
    capture: &Captured,
    facts: &[MinuteFact],
    ids: &Ids,
    part: u64,
    now: u64,
) -> Result<Value, EvidenceError> {
    let mut event = header(stream, capture, &ids.usage, part, now)?;
    let mut values: Vec<Value> = facts
        .iter()
        .zip(&ids.facts)
        .map(|(fact, id)| fact_value(capture, fact, id))
        .collect::<Result<_, _>>()?;
    values.sort_by(|a, b| a["fact_id"].as_str().cmp(&b["fact_id"].as_str()));
    event["kind"] = "usage".into();
    event["facts"] = values.into();
    Ok(event)
}

// formal: open — allocated_binding proves the custody requirement. The serde_json output needs a contract for field and coverage projection. | allocated_payload_keeps_custody_and_signed_fields
pub fn fact_value(capture: &Captured, fact: &MinuteFact, id: &str) -> Result<Value, EvidenceError> {
    let resource = &capture.resource;
    let allocation = &capture.source.allocation;
    if !allocated_binding(
        allocation.running,
        allocation.disk_gib > 0,
        resource.runtime_id.is_some() && resource.runtime_generation.is_some(),
        resource.home_id.is_some() && resource.home_generation.is_some(),
    ) {
        return Err(EvidenceError::MissingBinding);
    }
    let runtime_binding = resource
        .runtime_id
        .as_deref()
        .zip(resource.runtime_generation);
    let home_binding = resource
        .home_id
        .as_deref()
        .zip(resource.home_generation.as_deref());
    let coverage = |seconds| -> Result<Value, EvidenceError> {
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
