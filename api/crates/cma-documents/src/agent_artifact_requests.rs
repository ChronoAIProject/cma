use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use super::types::{valid_artifact_id, MAX_ARTIFACT_BYTES};
use crate::resource_access::ResourceAccessStoreError;
use crate::AgentId;

pub const MAX_ARTIFACT_PAGE: u16 = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishAgentArtifact {
    pub name: String,
    pub media_type: String,
    pub content_base64: String,
}
impl PublishAgentArtifact {
    pub fn content(&self) -> Result<Vec<u8>, ResourceAccessStoreError> {
        if self.name.is_empty()
            || self.name.len() > 160
            || self.name.trim() != self.name
            || matches!(self.name.as_str(), "." | "..")
            || self
                .name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
            || !matches!(
                self.media_type.as_str(),
                "text/plain"
                    | "text/markdown"
                    | "application/json"
                    | "application/pdf"
                    | "application/octet-stream"
                    | "image/png"
                    | "image/jpeg"
                    | "image/webp"
            )
            || self.content_base64.len() > MAX_ARTIFACT_BYTES.div_ceil(3) * 4
        {
            return Err(ResourceAccessStoreError::Invalid);
        }
        let bytes = STANDARD
            .decode(&self.content_base64)
            .map_err(|_| ResourceAccessStoreError::Invalid)?;
        if bytes.is_empty()
            || bytes.len() > MAX_ARTIFACT_BYTES
            || STANDARD.encode(&bytes) != self.content_base64
        {
            return Err(ResourceAccessStoreError::Invalid);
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
    pub fn validate(&self) -> Result<(), ResourceAccessStoreError> {
        if self.limit == 0
            || self.limit > MAX_ARTIFACT_PAGE
            || self
                .cursor
                .as_ref()
                .is_some_and(|cursor| !valid_artifact_id(cursor))
        {
            return Err(ResourceAccessStoreError::Invalid);
        }
        Ok(())
    }
}
