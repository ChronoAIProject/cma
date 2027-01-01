//! Decode the provider response and keep the original refusal text.

use serde::Deserialize;

use super::response_rules::{
    ornn_envelope, ornn_material_authority, ornn_reply_fields, OrnnEnvelopeError,
    OrnnMaterialError, OrnnReplyFieldsError,
};
use super::{invalid, AgentSkillResolutionError};

#[derive(Debug, Deserialize)]
struct OrnnEnvelope {
    data: Option<OrnnMaterial>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct OrnnMaterial {
    pub guid: String,
    pub name: String,
    pub version: String,
    #[serde(rename = "skillHash")]
    pub skill_hash: String,
    #[serde(default, rename = "isPrivate")]
    pub is_private: Option<bool>,
}

// formal: blocked — Decode the original body and preserve envelope and owner refusal precedence. | serde_json::from_slice | ornn_envelope and ornn_material_authority | agent_skill_response::reports_the_envelope_error_before_missing_or_supplied_material
pub fn decode_ornn_material(
    bytes: &[u8],
    public_only: bool,
    expected: &str,
    index: usize,
) -> Result<OrnnMaterial, AgentSkillResolutionError> {
    let envelope: OrnnEnvelope = serde_json::from_slice(bytes)
        .map_err(|_| invalid(index, "Ornn response is not valid JSON"))?;
    let material = ornn_envelope(envelope.error.is_some(), envelope.data).map_err(|error| {
        invalid(
            index,
            match error {
                OrnnEnvelopeError::ErrorPresent => "Ornn success response contains an error",
                OrnnEnvelopeError::DataMissing => "Ornn success response has no data",
            },
        )
    })?;
    ornn_material_authority(public_only, material.is_private, expected, &material.guid).map_err(
        |error| {
            invalid(
                index,
                match error {
                    OrnnMaterialError::PublicVisibilityRequired => {
                        "only explicitly public skills may be prepared for shared warm environments"
                    }
                    OrnnMaterialError::IdentityChanged => {
                        "Ornn response changed the skill identity"
                    }
                },
            )
        },
    )?;
    Ok(material)
}

// formal: core — Pass the original material fields and format the exact selected refusal | agent_skills::response_rules::ornn_reply_fields
pub fn validate_ornn_reply(
    requested: Option<&str>,
    material: &OrnnMaterial,
    index: usize,
) -> Result<(), AgentSkillResolutionError> {
    ornn_reply_fields(
        requested,
        &material.version,
        &material.name,
        &material.skill_hash,
    )
    .map_err(|error| {
        invalid(
            index,
            match error {
                OrnnReplyFieldsError::Release => "Ornn response changed the pinned version",
                OrnnReplyFieldsError::Name => "Ornn response has an invalid skill name",
                OrnnReplyFieldsError::Digest => "Ornn response has an invalid SHA-256",
            },
        )
    })
}
