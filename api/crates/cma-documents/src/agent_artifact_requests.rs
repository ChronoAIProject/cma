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
    // formal: blocked — str::trim and Base64 STANDARD decode and encode supply spelling observations. The proved header gates decoding. The proved content rule binds decoded size and canonical encoding.
    pub fn content(&self) -> Result<Vec<u8>, InvalidAgentArtifactRequest> {
        if !rules::artifact_upload_header(
            &self.name,
            self.name.trim() == self.name,
            &self.media_type,
            self.content_base64.len(),
        ) {
            return Err(InvalidAgentArtifactRequest);
        }
        let bytes = STANDARD
            .decode(&self.content_base64)
            .map_err(|_| InvalidAgentArtifactRequest)?;
        let size = bytes.len() as u64;
        let canonical =
            rules::artifact_size(size) && STANDARD.encode(&bytes) == self.content_base64;
        if !rules::artifact_upload_content(size, canonical) {
            return Err(InvalidAgentArtifactRequest);
        }
        Ok(bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentArtifactMetadata {
    pub id: String,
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
