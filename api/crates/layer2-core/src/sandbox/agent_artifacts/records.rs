use super::{
    types::{digest, valid_artifact_id, MAX_ARTIFACT_BYTES},
    PublishAgentArtifact, StoredAgentArtifact, StoredAgentArtifactMetadata,
};
use crate::resource_access::{ResourceAccessStoreError, ResourceCapability, ResourceTarget};

impl StoredAgentArtifactMetadata {
    pub fn validate(&self) -> Result<(), ResourceAccessStoreError> {
        self.authorization.validate()?;
        PublishAgentArtifact {
            name: self.metadata.name.clone(),
            media_type: self.metadata.media_type.clone(),
            content_base64: "eA==".into(),
        }
        .content()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        if !valid_artifact_id(&self.metadata.id)
            || self.metadata.agent_id != self.binding.agent_id
            || !(1..=MAX_ARTIFACT_BYTES as u64).contains(&self.metadata.size_bytes)
            || self.metadata.sha256.len() != 64
            || !self
                .metadata
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || crate::seconds_from_rfc3339(&self.metadata.created_at).is_none()
            || self.authorization.target
                != (ResourceTarget::Agent {
                    agent_id: self.binding.agent_id.clone(),
                })
            || self.authorization.owner != self.binding.owner
            || self.authorization.sandbox_id != self.binding.sandbox_id
            || self.authorization.sandbox_created_at != self.binding.sandbox_created_at
            || self.authorization.capability != ResourceCapability::ManageSharing
            || self.authorization.captured_at != self.metadata.created_at
        {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        Ok(())
    }
}

impl StoredAgentArtifact {
    pub fn content(&self) -> Result<Vec<u8>, ResourceAccessStoreError> {
        self.authorization.validate()?;
        let bytes = PublishAgentArtifact {
            name: self.metadata.name.clone(),
            media_type: self.metadata.media_type.clone(),
            content_base64: self.content_base64.clone(),
        }
        .content()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        if !valid_artifact_id(&self.metadata.id)
            || self.metadata.agent_id != self.binding.agent_id
            || self.metadata.size_bytes != bytes.len() as u64
            || self.metadata.sha256 != digest(&bytes)
            || crate::seconds_from_rfc3339(&self.metadata.created_at).is_none()
            || self.authorization.target
                != (ResourceTarget::Agent {
                    agent_id: self.binding.agent_id.clone(),
                })
            || self.authorization.owner != self.binding.owner
            || self.authorization.sandbox_id != self.binding.sandbox_id
            || self.authorization.sandbox_created_at != self.binding.sandbox_created_at
            || self.authorization.capability != ResourceCapability::ManageSharing
            || self.authorization.captured_at != self.metadata.created_at
        {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        Ok(bytes)
    }
}
