use crate::resource_access::{ResourceAccessStoreError, ResourceOwner};
use crate::sandbox::{Agent, AgentListQuery, Workspace, Worktree};
use crate::SubjectId;

use super::{AgentChannelUsageSnapshot, PageRequest, SandboxStoreError};

#[derive(Default)]
pub struct PersonalAgentProvenanceScan {
    pub complete: Vec<AgentChannelUsageSnapshot>,
    pub omitted: Vec<AgentProvenanceOmission>,
}

/// The retained lineage of a personally owned Agent whose exact Sandbox was
/// absent in the scan. This evidence authorizes no projection.
#[derive(PartialEq, Eq)]
pub struct AgentProvenanceOmission {
    pub agent: Agent,
    pub workspace: Workspace,
    pub worktree: Worktree,
}

/// Internal selection scope, never caller-supplied authority. Organization scope
/// includes explicit ownership and active grants, with overlap deduplicated.
#[async_trait::async_trait]
pub trait AgentProvenanceInventoryStore: Send + Sync {
    /// Stable Agent-ID order, at most limit + 1 snapshots including lookahead.
    /// Select by scope and ordinary filters before bounding the scan. Capture
    /// ancestry, policy and creation evidence under one storage snapshot. The
    /// caller must authorize every candidate, including excluded/lookahead rows.
    async fn scan_agent_provenance_inventory(
        &self,
        scope: &ResourceOwner,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Vec<AgentChannelUsageSnapshot>, SandboxStoreError>;

    async fn scan_personal_agent_provenance_inventory(
        &self,
        owner: &SubjectId,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<PersonalAgentProvenanceScan, SandboxStoreError> {
        let complete = self
            .scan_agent_provenance_inventory(
                &ResourceOwner::Person {
                    subject: owner.clone(),
                },
                query,
                page,
            )
            .await?;
        Ok(PersonalAgentProvenanceScan {
            complete,
            omitted: Vec::new(),
        })
    }

    /// Reprove every captured omission in one fresh snapshot before release.
    async fn revalidate_personal_agent_provenance_omissions(
        &self,
        _omitted: &[AgentProvenanceOmission],
        _scan_limit: u16,
    ) -> Result<(), ResourceAccessStoreError> {
        Err(ResourceAccessStoreError::Unavailable)
    }

    /// Explicit incoming shares only, across freshly verified organizations.
    /// Excludes the recipient's personally owned Agents before bounding the page.
    async fn scan_shared_agent_provenance_inventory(
        &self,
        recipient: &crate::SubjectId,
        organizations: &[crate::SubjectId],
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Vec<AgentChannelUsageSnapshot>, SandboxStoreError>;
}
