//! Authoritative ownership/share snapshots and compare-and-swap mutations.
//! Stores implement this against the same resource transaction boundary used
//! by Agent dispatch; historical receipts cannot substitute for current reads.

use serde::{Deserialize, Serialize};

use crate::{AgentId, SandboxId, SubjectId};

use super::{ResourceActor, ResourceOwner, ResourceScope, ResourceShare};

pub use cma_types::resource_access::ResourceTarget;

/// Explicit organization evidence belongs in the atomic new-Sandbox admission.
/// This is never inferred from a subject string or a configuring human's name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrganizationOwnershipEvidence {
    pub issuer: String,
    pub organization: SubjectId,
    pub admitted_by: ResourceActor,
    pub verified_at: String,
}

/// Additive sidecar. Missing sidecars mean Person(the aggregate's owner).
/// The Sandbox creation timestamp fences later accidental ID reuse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourcePolicyRecord {
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: String,
    pub owner: ResourceOwner,
    pub organization_evidence: Option<OrganizationOwnershipEvidence>,
    pub revision: u64,
}

impl ResourcePolicyRecord {
    /// Inventory selectors must distinguish an explicit organization before
    /// pagination, including the hidden lookahead used to produce a cursor.
    pub fn personal_owner_of(
        &self,
        sandbox: &crate::sandbox::Sandbox,
    ) -> Result<bool, ResourceAccessStoreError> {
        self.validate()?;
        self.matched_incarnation(&sandbox.id, &sandbox.created_at, &sandbox.owner)
    }

    fn matched_incarnation(
        &self,
        sandbox: &SandboxId,
        created_at: &str,
        owner: &SubjectId,
    ) -> Result<bool, ResourceAccessStoreError> {
        use cma_access::store_records::{policy_incarnation, PolicyIncarnation};

        policy_incarnation(
            PolicyIncarnation {
                sandbox: &self.sandbox_id,
                created_at: &self.sandbox_created_at,
                owner: &self.owner,
            },
            sandbox,
            created_at,
            owner,
        )
        .ok_or(ResourceAccessStoreError::Corrupt)
    }

    pub fn validate(&self) -> Result<(), ResourceAccessStoreError> {
        use cma_access::store_records::{policy_sidecar_valid, PolicyOrganizationEvidence};

        let evidence =
            self.organization_evidence
                .as_ref()
                .map(|evidence| PolicyOrganizationEvidence {
                    issuer: &evidence.issuer,
                    organization: &evidence.organization,
                    admitted_by: &evidence.admitted_by,
                    verified_at: &evidence.verified_at,
                });
        if !policy_sidecar_valid(
            &self.sandbox_id,
            &self.sandbox_created_at,
            &self.owner,
            evidence,
            self.revision,
        ) {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePolicyFence {
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: String,
    /// Zero denotes an absent sidecar, never an implicit organization.
    pub policy_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceAccessSnapshot {
    pub lineage: super::ResourceLineage,
    pub policy: Option<ResourcePolicyRecord>,
    pub shares: Vec<ResourceShare>,
}

/// A fresh, consistent release fence, including explicit inventory parents.
pub struct PersonalAgentInventoryFence {
    pub agents: Vec<ResourceAccessSnapshot>,
    pub parents: Vec<ResourceAccessSnapshot>,
}

/// Current evidence for the personal list when an exact Sandbox is absent.
pub struct PersonalAgentOrphanFence {
    pub complete: Vec<ResourceAccessSnapshot>,
    pub orphaned: Vec<crate::sandbox::Agent>,
}

/// Minimal authoritative Sandbox fields verified by a personal page release fence.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalSandboxFenceRoot {
    pub id: SandboxId,
    pub owner: SubjectId,
    pub created_at: String,
    pub status: crate::sandbox::SandboxStatus,
    pub revision: u64,
}

/// Fresh personal Sandbox authority captured in one snapshot session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalSandboxFence {
    pub sandbox: PersonalSandboxFenceRoot,
    pub policy: Option<ResourcePolicyRecord>,
    pub shares: Vec<ResourceShare>,
}

impl PersonalSandboxFence {
    pub fn from_snapshot(
        snapshot: ResourceAccessSnapshot,
    ) -> Result<Self, ResourceAccessStoreError> {
        if !cma_access::store_records::personal_snapshot_root_only(
            snapshot.lineage.workspace.as_ref(),
            snapshot.lineage.worktree.as_ref(),
            snapshot.lineage.agent.as_ref(),
        ) {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        let sandbox = snapshot.lineage.sandbox;
        Ok(Self {
            sandbox: PersonalSandboxFenceRoot {
                id: sandbox.id,
                owner: sandbox.owner,
                created_at: sandbox.created_at,
                status: sandbox.status,
                revision: sandbox.revision,
            },
            policy: snapshot.policy,
            shares: snapshot.shares,
        })
    }

    pub fn scope(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceScope, ResourceAccessStoreError> {
        let root = &self.sandbox;
        if !cma_access::store_records::personal_scope_root_valid(
            target,
            &root.id,
            &root.owner,
            root.revision,
        ) {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        validate_scope(
            &root.id,
            &root.owner,
            &root.created_at,
            None,
            self.policy.as_ref(),
            &self.shares,
        )
    }
}

fn validate_scope(
    sandbox_id: &SandboxId,
    sandbox_owner: &SubjectId,
    sandbox_created_at: &str,
    agent_id: Option<AgentId>,
    policy: Option<&ResourcePolicyRecord>,
    shares: &[ResourceShare],
) -> Result<ResourceScope, ResourceAccessStoreError> {
    use cma_access::store_records::{scope_share_header, ScopeShareHeader};

    match scope_share_header(shares, policy.map(|policy| policy.revision)) {
        ScopeShareHeader::Valid => {}
        ScopeShareHeader::Capacity => return Err(ResourceAccessStoreError::Capacity),
        ScopeShareHeader::Corrupt => return Err(ResourceAccessStoreError::Corrupt),
    }
    let owner = match policy {
        None => ResourceOwner::Person {
            subject: sandbox_owner.clone(),
        },
        Some(policy) => {
            policy.validate()?;
            policy.matched_incarnation(sandbox_id, sandbox_created_at, sandbox_owner)?;
            policy.owner.clone()
        }
    };
    let scope = ResourceScope {
        sandbox_id: sandbox_id.clone(),
        agent_id,
        owner,
        // No isolation is inferred from a worktree, home or number of Agents.
        sharing_isolation: super::SharingIsolation::Unproved,
    };
    if !cma_access::store_records::retained_scope_shares_valid(&scope, shares) {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    Ok(scope)
}

impl ResourceAccessSnapshot {
    pub fn scope(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceScope, ResourceAccessStoreError> {
        self.lineage.validate(target)?;
        let root = &self.lineage.sandbox;
        validate_scope(
            &root.id,
            &root.owner,
            &root.created_at,
            self.lineage.agent.as_ref().map(|agent| agent.id.clone()),
            self.policy.as_ref(),
            &self.shares,
        )
    }

    pub fn fence(&self) -> ResourcePolicyFence {
        ResourcePolicyFence {
            sandbox_id: self.lineage.sandbox.id.clone(),
            sandbox_created_at: self.lineage.sandbox.created_at.clone(),
            policy_revision: self.policy.as_ref().map_or(0, |policy| policy.revision),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResourceAccessStoreError {
    #[error("share recipient is unavailable")]
    ShareRecipientUnavailable,
    #[error("resource not found")]
    NotFound,
    #[error("resource authorization changed")]
    Conflict,
    #[error("resource authorization data is inconsistent")]
    Corrupt,
    #[error("Agent authorization snapshot is missing its Sandbox")]
    AgentSandboxAbsent(Box<crate::sandbox::Agent>),
    #[error("resource authorization store is unavailable")]
    Unavailable,
    #[error("interactive Agent sharing requires independent isolation or a compatible whole-Sandbox grant")]
    UnsafeInteractiveShare,
    #[error("resource share capacity reached")]
    Capacity,
    #[error("resource share command is invalid")]
    Invalid,
    #[error("idempotency key was already used for a different share command")]
    IdempotencyConflict,
}

#[async_trait::async_trait]
pub trait ResourceAccessStore: Send + Sync {
    /// Verify the durable Create and command release that authorize one startup input.
    async fn manual_startup_command_is_current(
        &self,
        _envelope: &crate::sandbox::agent_io::AgentCommandEnvelope,
    ) -> Result<bool, ResourceAccessStoreError> {
        Ok(false)
    }

    /// Optional fresh authority for a previously selected personal Sandbox page.
    /// Capture all selected Sandboxes, their resource policies, and active Sandbox
    /// shares consistently in one snapshot session, preserving request order.
    /// `None` retains `resource_access_snapshots`; errors never select fallback.
    async fn personal_sandbox_page_fence(
        &self,
        _sandboxes: &[crate::sandbox::Sandbox],
    ) -> Result<Option<Vec<PersonalSandboxFence>>, ResourceAccessStoreError> {
        Ok(None)
    }

    /// Optional fresh authority for a previously selected personal Agent page.
    /// Capture all selected resources consistently, preserve request order and
    /// refuse missing targets. None retains the established per-row path; errors
    /// must never select fallback. No authority is cached across requests.
    /// Selected parent identifiers are lookup hints only; consumers must compare
    /// each complete current Agent with its selected row and validate its scope.
    async fn personal_agent_page_fence(
        &self,
        _agents: &[crate::sandbox::Agent],
    ) -> Result<Option<Vec<ResourceAccessSnapshot>>, ResourceAccessStoreError> {
        Ok(None)
    }

    /// Only a confirmed absent Sandbox with intact personal ancestry can
    /// yield an orphan. Other inventory and resource reads still need a root.
    async fn personal_agent_orphan_fence(
        &self,
        _agents: &[crate::sandbox::Agent],
    ) -> Result<Option<PersonalAgentOrphanFence>, ResourceAccessStoreError> {
        Ok(None)
    }

    /// Optional fresh authority for an organization Agent page. Implementors
    /// may return one set-based fence; None retains the plural legacy path.
    async fn organization_agent_page_fence(
        &self,
        _agents: &[crate::sandbox::Agent],
    ) -> Result<Option<Vec<ResourceAccessSnapshot>>, ResourceAccessStoreError> {
        Ok(None)
    }

    /// At most two Sandbox/Workspace filters and one page with hidden lookahead.
    /// Empty Agents allow initial parent authorization on the same bounded path.
    async fn personal_agent_inventory_fence(
        &self,
        _agents: &[crate::sandbox::Agent],
        _parents: &[ResourceTarget],
    ) -> Result<Option<PersonalAgentInventoryFence>, ResourceAccessStoreError> {
        Ok(None)
    }

    /// Fresh facts for a bounded observation cohort. Results correspond to the
    /// requested IDs; one missing resource must not erase independent readers.
    /// Facts are not permission and must be evaluated for every requesting actor.
    async fn agent_observation_snapshots(
        &self,
        agents: &[AgentId],
    ) -> Result<
        Vec<Result<ResourceAccessSnapshot, ResourceAccessStoreError>>,
        ResourceAccessStoreError,
    > {
        if agents.len() > 100 {
            return Err(ResourceAccessStoreError::Capacity);
        }
        let mut snapshots = Vec::with_capacity(agents.len());
        for agent_id in agents {
            snapshots.push(
                self.resource_access_snapshot(&ResourceTarget::Agent {
                    agent_id: agent_id.clone(),
                })
                .await,
            );
        }
        Ok(snapshots)
    }

    /// Sandbox-ID ordered candidates covered by explicit organization ownership
    /// or whole-Sandbox grants. Filter/deduplicate before returning limit + 1;
    /// narrow Agent grants must never supply parent inventory candidates.
    async fn organization_sandboxes(
        &self,
        organization: &SubjectId,
        query: &crate::sandbox::OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError>;

    /// Whole-Sandbox incoming grants across verified current organizations.
    /// Exclude the recipient's own personal resources and deduplicate before
    /// returning at most limit + 1 ordered snapshots, including the lookahead.
    async fn shared_sandboxes(
        &self,
        recipient: &SubjectId,
        organizations: &[SubjectId],
        query: &crate::sandbox::OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError>;

    /// Agent-ID ordered organization inventory, filtered before pagination and
    /// deduplicated across org ownership and overlapping grants. Return at most
    /// limit + 1 snapshots so the service can authorize the lookahead too. These
    /// are internal candidates; callers still need fresh organization authority.
    async fn organization_agents(
        &self,
        organization: &SubjectId,
        query: &crate::sandbox::AgentListQuery,
        page: &crate::sandbox::store::PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError>;

    /// One snapshot includes the complete ancestry, current owner kind and only
    /// grants that cover this exact resource. The caller must authorize before
    /// exposing any returned aggregate, including parent metadata.
    async fn resource_access_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError>;

    /// Read a coherent authority snapshot using a cancellation-safe read.
    async fn resource_access_observation_snapshot(
        &self,
        _target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        Err(ResourceAccessStoreError::Unavailable)
    }

    /// Initial detail reads may distinguish an absent joined Sandbox so the
    /// service can seek a separate owner-only refusal. This grants no access.
    async fn agent_projection_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        self.resource_access_snapshot(target).await
    }

    async fn confirm_agent_projection_orphan(
        &self,
        _agent: &crate::sandbox::Agent,
    ) -> Result<bool, ResourceAccessStoreError> {
        Ok(false)
    }

    /// Read several current snapshots under one store transaction. Implementors
    /// should keep the reads in one session so inventory release validation does
    /// not open one connection checkout per row. The default preserves the
    /// existing behavior for lightweight stores and test doubles.
    async fn resource_access_snapshots(
        &self,
        targets: &[ResourceTarget],
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        let mut snapshots = Vec::with_capacity(targets.len());
        for target in targets {
            snapshots.push(self.resource_access_snapshot(target).await?);
        }
        Ok(snapshots)
    }

    /// Whether this store shares durability with the command ledger and can
    /// verify personal-owner lineage, policy, and standing inside a single
    /// command reservation transaction.
    fn supports_direct_personal_command_admission(&self) -> bool {
        false
    }
}
