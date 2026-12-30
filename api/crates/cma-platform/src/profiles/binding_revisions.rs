//! Binding records already own the immutable plan; do not create catalogue drafts.

use crate::ids::{AgentProfileId, SandboxProfileId, SubjectId, WorkspaceProfileId};
use crate::rules::{binding_profile_key, require_bound_profile, RetainedProfileKind};

use super::{
    content_digest, AgentProfileContent, AgentProfileRevision, ProfileStoreError,
    SandboxProfileContent, SandboxProfileRevision, WorkspaceProfileContent,
    WorkspaceProfileRevision,
};

pub struct BindingProfileSource<'a> {
    pub id: &'a str,
    pub owner: &'a SubjectId,
    pub created_at: &'a str,
}

impl BindingProfileSource<'_> {
    // formal: blocked — The Serde JSON codec supplies the configured content digest or serialization refusal. | rules::binding_profile_key
    pub fn agent(
        &self,
        content: &AgentProfileContent,
    ) -> Result<AgentProfileRevision, ProfileStoreError> {
        let (id, revision) = self.identity(RetainedProfileKind::Agent, content)?;
        Ok(AgentProfileRevision {
            profile_id: AgentProfileId(id),
            revision,
            digest: content_digest(content)?,
            content: content.clone(),
            published_at: self.created_at.to_owned(),
        })
    }

    // formal: blocked — The Serde JSON codec supplies the configured content digest or serialization refusal. | rules::require_bound_profile, rules::binding_profile_key
    pub fn workspace(
        &self,
        content: Option<&WorkspaceProfileContent>,
    ) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
        let content = require_bound_profile(content, ProfileStoreError::NotFound)?;
        let (id, revision) = self.identity(RetainedProfileKind::Workspace, content)?;
        Ok(WorkspaceProfileRevision {
            profile_id: WorkspaceProfileId(id),
            revision,
            digest: content_digest(content)?,
            content: content.clone(),
            published_at: self.created_at.to_owned(),
        })
    }

    // formal: blocked — The Serde JSON codec supplies the configured content digest or serialization refusal. | rules::require_bound_profile, rules::binding_profile_key
    pub fn sandbox(
        &self,
        content: Option<&SandboxProfileContent>,
    ) -> Result<SandboxProfileRevision, ProfileStoreError> {
        let content = require_bound_profile(content, ProfileStoreError::NotFound)?;
        let (id, revision) = self.identity(RetainedProfileKind::Sandbox, content)?;
        Ok(SandboxProfileRevision {
            profile_id: SandboxProfileId(id),
            revision,
            digest: content_digest(content)?,
            content: content.clone(),
            published_at: self.created_at.to_owned(),
        })
    }

    // formal: blocked — The Serde JSON codec hashes the ordered binding ID, owner and content tuple or returns its serialization refusal. | rules::binding_profile_key
    fn identity(
        &self,
        kind: RetainedProfileKind,
        content: &impl serde::Serialize,
    ) -> Result<(String, u32), ProfileStoreError> {
        let digest = content_digest(&(self.id, self.owner, content))?;
        Ok(binding_profile_key(kind, &digest))
    }
}
