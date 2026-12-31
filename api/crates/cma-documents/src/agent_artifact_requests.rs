use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::deliverable_reference_rules as rules;
use cma_types::AgentId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Maximum number of entries requested in an Agent artifact page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ARTIFACT_PAGE: u16 = 50;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(not(verus_keep_ghost), error("resource share command is invalid"))]
pub struct InvalidAgentArtifactRequest;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishAgentArtifact {
    pub name: String,
    pub media_type: String,
    pub content_base64: String,
}
impl PublishAgentArtifact {
    // formal: no decision — Borrow the three request fields and delegate to the upload decoder.
    pub fn content(&self) -> Result<Vec<u8>, InvalidAgentArtifactRequest> {
        decode_artifact_upload(&self.name, &self.media_type, &self.content_base64)
    }
}

// formal: core — Base64 STANDARD decodes and re-encodes the body. artifact_upload_header gates decoding, and artifact_upload_content binds the actual bytes and both spellings. | deliverable_reference_rules::artifact_upload_content
pub fn decode_artifact_upload(
    name: &str,
    media_type: &str,
    content_base64: &str,
) -> Result<Vec<u8>, InvalidAgentArtifactRequest> {
    if !rules::artifact_upload_header(name, media_type, content_base64.len()) {
        return Err(InvalidAgentArtifactRequest);
    }
    let bytes = STANDARD
        .decode(content_base64)
        .map_err(|_| InvalidAgentArtifactRequest)?;
    if !rules::artifact_size(bytes.len() as u64) {
        return Err(InvalidAgentArtifactRequest);
    }
    let encoded = STANDARD.encode(&bytes);
    if !rules::artifact_upload_content(&bytes, &encoded, content_base64) {
        return Err(InvalidAgentArtifactRequest);
    }
    Ok(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentArtifactMetadata {
    pub id: String,
    #[serde(with = "crate::codec::AgentIdWire")]
    pub agent_id: AgentId,
    pub name: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct ArtifactPageRequest {
    pub limit: u16,
    pub cursor: Option<String>,
}
impl ArtifactPageRequest {
    // formal: core — Validate the supplied limit and borrow the optional cursor without changing it. | deliverable_reference_rules::artifact_page_request
    pub fn validate(&self) -> Result<(), InvalidAgentArtifactRequest> {
        rules::artifact_page_request(self.limit, self.cursor.as_deref())
    }
}
