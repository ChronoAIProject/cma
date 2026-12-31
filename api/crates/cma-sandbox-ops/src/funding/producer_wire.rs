//! Provider wire value projections for prepaid Sandbox funding.
use super::{EvidenceRequest, FundingError, FundingWindow};
use crate::funding_wire_rules::{
    producer_allocation, producer_evidence_identity, producer_identity, producer_integer,
    FundingEvidenceReply, FundingWindowIdentity,
};
use layer2_core::sandbox_usage::Allocation;

// formal: blocked — Construct exactly the producer allocation JSON fields from the retained source | funding_wire::producer_allocation_rule
pub fn allocation(value: &Allocation) -> serde_json::Value {
    serde_json::json!({"cpu_millis":value.cpu_millis,"memory_mib":value.memory_mib,"disk_gib":value.disk_gib})
}
// formal: blocked — Read a nonempty JSON string and preserve the existing missing-field error | funding_wire::producer_identity_rule
pub fn field(value: &serde_json::Value, key: &str) -> Result<String, FundingError> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| FundingError::Invalid(format!("producer response missing {key}")))
}
// formal: core — Validate the one original UUID spelling and preserve the exact existing refusal | funding_wire_rules::producer_identity
pub fn identity(value: &serde_json::Value, key: &str) -> Result<String, FundingError> {
    let text = field(value, key)?;
    let invalid = || FundingError::Invalid(format!("producer response has invalid {key}"));
    if !producer_identity(text.as_bytes()) {
        return Err(invalid());
    }
    Ok(text)
}
// formal: core — Parse the exact JSON u64 and apply the signed persistence bound | funding_wire_rules::producer_integer
fn integer(value: &serde_json::Value, key: &str) -> Result<u64, FundingError> {
    producer_integer(value[key].as_u64())
        .ok_or_else(|| FundingError::Invalid(format!("producer response has invalid {key}")))
}
// formal: blocked — Parse the existing JSON allocation widths; exact running selection is proved | funding_wire::producer_allocation_rule
pub fn parse_allocation(value: &serde_json::Value) -> Result<Allocation, FundingError> {
    let part = |key| {
        u32::try_from(integer(value, key)?)
            .map_err(|_| FundingError::Invalid("producer allocation overflow".into()))
    };
    let cpu_millis = part("cpu_millis")?;
    let memory_mib = part("memory_mib")?;
    Ok(Allocation {
        running: producer_allocation(cpu_millis, memory_mib),
        cpu_millis,
        memory_mib,
        disk_gib: part("disk_gib")?,
    })
}
// formal: blocked — Carry the exact fields and original receipt JSON into the existing funding port record | funding_wire::producer_identity_rule
pub fn window(value: serde_json::Value) -> Result<FundingWindow, FundingError> {
    Ok(FundingWindow {
        request_id: identity(&value, "request_id")?,
        quote_id: identity(&value, "quote_id")?,
        window_id: identity(&value, "window_id")?,
        owner_id: identity(&value, "owner_id")?,
        sandbox_id: field(&value, "sandbox_id")?,
        runtime_generation: integer(&value, "runtime_generation")?,
        allocation: parse_allocation(&value["allocation"])?,
        covered_from: integer(&value, "covered_from")?,
        covered_until: integer(&value, "covered_until")?,
        receipt: value,
    })
}

// formal: core — Compare the original acknowledgement fields with the exact requested funding evidence identity | funding_wire_rules::producer_evidence_identity
pub fn evidence_acknowledged(value: &serde_json::Value, request: &EvidenceRequest) -> bool {
    producer_evidence_identity(
        FundingEvidenceReply {
            accepted: value["evidence_accepted"].as_bool(),
            window: value["window_id"].as_str(),
            owner: value["owner_id"].as_str(),
            sandbox: value["sandbox_id"].as_str(),
            generation: value["runtime_generation"].as_u64(),
        },
        FundingWindowIdentity {
            window: &request.window_id,
            owner: &request.owner_id,
            sandbox: &request.sandbox_id,
            generation: request.runtime_generation,
        },
    )
}
