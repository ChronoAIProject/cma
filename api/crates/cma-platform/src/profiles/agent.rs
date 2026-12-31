use serde::{Deserialize, Serialize};

use crate::ids::{AgentProfileId, SubjectId};

use super::common::{validate_metadata, AgentProfileRef, ProfileError, ProfileVisibility};
use super::content_digest;
use super::validation::validate_internal_visibility;

pub use cma_sandbox_domain::profiles::agent::{
    AgentProfileContent, AgentProfileRevision, AgentProfileSnapshot, PermissionLevel, SkillRef,
    SkillSource, ThinkingEffort,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProfile {
    /// Immutable service-owned snapshot, excluded from profile management.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    pub id: AgentProfileId,
    pub owner: SubjectId,
    pub name: String,
    pub description: String,
    pub visibility: ProfileVisibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<AgentProfileRef>,
    #[serde(default)]
    pub uses_count: u64,
    pub draft: AgentProfileContent,
    pub draft_version: u64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at: Option<String>,
}

impl AgentProfile {
    pub fn validate(&self) -> Result<(), ProfileError> {
        validate_internal_visibility(self.internal, self.visibility)?;
        validate_metadata(&self.name, &self.description)?;
        self.draft.validate()
    }

    pub fn publish(
        &self,
        revision: u32,
        published_at: String,
    ) -> Result<AgentProfileRevision, ProfileError> {
        self.validate()?;
        Ok(AgentProfileRevision {
            profile_id: self.id.clone(),
            revision,
            digest: content_digest(&self.draft)?,
            content: self.draft.clone(),
            published_at,
        })
    }
}
