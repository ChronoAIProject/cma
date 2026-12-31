use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};

use super::{codec_rules, corrupt, digest};
use crate::rules::{
    envelope_mode, known_agent_version, retained_text, segmented_fields, EnvelopeMode,
    EnvelopeRefusal,
};

// formal: core — Read the stored Agent version in either historical BSON integer width. | BSON | Project the actual integer variant and original payload. | agent_log_segments::codec_rules::stored_agent_version
fn agent_version(document: &Document) -> Option<i64> {
    let stored = match document.get("document_schema_version") {
        Some(Bson::Int64(version)) => codec_rules::AgentVersion::Int64(*version),
        Some(Bson::Int32(version)) => codec_rules::AgentVersion::Int32(*version),
        _ => codec_rules::AgentVersion::Other,
    };
    codec_rules::stored_agent_version(stored)
}

/// Accepts only the Agent document schema versions this reader understands.
// formal: core — Refuse an unsupported original Agent version. | BSON and error formatting | Apply the known-version rule to the original decoded value. | rules::known_agent_version
pub fn require_agent_version(document: &Document) -> Result<(), String> {
    if known_agent_version(agent_version(document)) {
        Ok(())
    } else {
        Err("unsupported Agent document schema version".into())
    }
}

/// Minimal discriminator validation is also used by projected aggregate reads.
// formal: core — Validate the retained envelope discriminator and segmented fields. | BSON boundary | Read marker presence and the original typed values. | rules::envelope_mode
pub fn read_format(document: &Document) -> Result<Option<(&str, i64)>, SandboxStoreError> {
    let has_segment_fields = [
        "agent_log_format",
        "agent_log_incarnation",
        "agent_log_head_revision",
    ]
    .iter()
    .any(|key| document.contains_key(*key));
    match envelope_mode(agent_version(document), has_segment_fields) {
        Ok(EnvelopeMode::Legacy) => return Ok(None),
        Ok(EnvelopeMode::Segmented) => {}
        Err(EnvelopeRefusal::Unsupported) => {
            return Err(SandboxStoreError::Corrupt(
                "unsupported Agent document schema version".into(),
            ));
        }
        Err(EnvelopeRefusal::MixedLegacy) => return Err(corrupt()),
    }
    let incarnation = document
        .get_str("agent_log_incarnation")
        .map_err(|_| corrupt())?;
    let revision = document
        .get_i64("agent_log_head_revision")
        .map_err(|_| corrupt())?;
    segmented_fields(
        document.get_str("agent_log_format").ok(),
        incarnation.as_bytes(),
        revision,
    )
    .map_err(|()| corrupt())?;
    Ok(Some((incarnation, revision)))
}

/// Rejects a segmented document whose log incarnation belongs to another Agent.
// formal: core — Bind the segmented log to the Agent incarnation. | BSON, aggregate and digest boundary | Derive the original digest only for segmented records. | rules::retained_text
pub fn validate_identity(
    document: &Document,
    agent: &layer2_core::sandbox::Agent,
) -> Result<(), SandboxStoreError> {
    if let Some((incarnation, _)) = read_format(document)? {
        retained_text(Some(incarnation), &digest::incarnation(agent)).map_err(|()| corrupt())?;
    }
    Ok(())
}
