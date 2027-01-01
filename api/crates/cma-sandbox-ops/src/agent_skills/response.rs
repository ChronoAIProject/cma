//! Decode the provider response and keep the original refusal text.

use serde::Deserialize;

use super::response_rules::{
    ornn_envelope, ornn_material_authority, ornn_response_release, OrnnEnvelopeError, OrnnMaterialError,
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

// formal: core — Format the refusal selected from the original request and provider release | agent_skills::response_rules::ornn_response_release
pub fn validate_ornn_release(
    requested: Option<&str>,
    observed: &str,
    index: usize,
) -> Result<(), AgentSkillResolutionError> {
    if ornn_response_release(requested, observed) {
        Ok(())
    } else {
        Err(invalid(index, "Ornn response changed the pinned version"))
    }
}
