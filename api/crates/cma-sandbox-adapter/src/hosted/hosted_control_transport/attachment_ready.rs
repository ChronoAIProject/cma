use super::attachment_ready_policy::{
    retained_ready_evidence_allowed, retained_ready_text_allowed,
};
use cma_runtime_wire::{
    agent_capacity_recovery::RetainedOutputBoundary, runtime_failure::WireValueError,
};

// formal: blocked — Decode and validate exact retained Ready evidence. | Serde JSON and UUID decoding | Pass the actual Text length, stream, cursor and digest to the proved retained Ready rules. | retained_attachment_ready::real_ready_decode_checks_stream_digest_and_all_cursor_edges
pub fn validated_retained_boundary(
    text: Option<&str>,
    expected_stream: Option<uuid::Uuid>,
) -> Result<(uuid::Uuid, u64), WireValueError> {
    #[cfg_attr(not(verus_keep_ghost), derive(serde::Deserialize))]
    #[cfg_attr(not(verus_keep_ghost), serde(rename_all = "camelCase"))]
    struct ReadyEvidence {
        reattached_output: RetainedOutputEvidence,
    }

    #[cfg_attr(not(verus_keep_ghost), derive(serde::Deserialize))]
    #[cfg_attr(not(verus_keep_ghost), serde(rename_all = "camelCase", deny_unknown_fields))]
    struct RetainedOutputEvidence {
        boundary: RetainedOutputBoundary,
        acknowledged_payload_sha256: Option<String>,
    }

    let invalid =
        || WireValueError::Rejected("runtime Ready has invalid retained output evidence".into());
    if !retained_ready_text_allowed(text.map(str::len)) {
        return Err(invalid());
    }
    let text = text.ok_or_else(invalid)?;
    let ready: ReadyEvidence = serde_json::from_str(text).map_err(|_| invalid())?;
    let evidence = ready.reattached_output;
    let boundary = evidence.boundary;
    let stream = uuid::Uuid::parse_str(&boundary.stream_id).map_err(|_| invalid())?;
    if !retained_ready_evidence_allowed(
        stream.as_u128(),
        expected_stream.map(|stream| stream.as_u128()),
        boundary.acknowledged_through,
        boundary.first_retained,
        boundary.observed_through,
        evidence.acknowledged_payload_sha256.as_deref(),
    ) {
        return Err(invalid());
    }
    Ok((stream, boundary.first_retained))
}
