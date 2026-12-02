use async_trait::async_trait;

use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use crate::ids::{WorkspaceId, WorktreeId};
use crate::profiles::validate_workspace_name;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::workspace::SANDBOX_HOME;
use crate::sandbox::{
    AgentStatus, SandboxOrigin, SandboxStatus, WorkspaceOrigin, WorkspaceStatus, Worktree,
};

use super::{
    Agent, Sandbox, SandboxStoreError, Workspace, WorkspaceEffectState, WorkspaceEffectTarget,
};

pub type WorkspaceDueKey = (String, WorkspaceId);
pub type WorkspaceDuePage = (Vec<WorkspaceId>, Option<WorkspaceDueKey>);

#[derive(Clone)]
pub(super) struct MemoryAgentDeleteWitness {
    pub(super) lease: ActiveOpLease,
    pub(super) agent_revision: u64,
    pub(super) worktree_id: WorktreeId,
    pub(super) worktree_revision: u64,
    pub(super) terminal_seq: u64,
}

impl WorkspaceEffectState {
    pub(super) fn admitted(
        previous: Option<&Self>,
        workspace: &Workspace,
        kind: MajorOpKind,
        at: i64,
    ) -> Result<Self, SandboxStoreError> {
        let operation = match kind {
            MajorOpKind::CreateWorkspace => workspace
                .work
                .prepare_recovery
                .as_ref()
                .and_then(|recovery| recovery.attempts.last())
                .map_or_else(
                    || format!("workspace:{}:create", workspace.id),
                    |attempt| attempt.operation_id.clone(),
                ),
            MajorOpKind::RemoveWorkspace => {
                format!("workspace:{}:remove:{}", workspace.id, workspace.revision)
            }
            _ => return Err(SandboxStoreError::Conflict),
        };
        let mut lease = ActiveOpLease::successor(
            previous.map(|state| &state.lease),
            operation,
            kind,
            "workspace-admission".into(),
            at,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        lease.lease_until_ms = at;
        Ok(Self {
            originating_fence: lease.op_fence,
            lease,
            discarded_initialization: None,
            target: None,
            agents: Vec::new(),
            worktrees: Vec::new(),
            directory_removal: None,
        })
    }

    pub(super) fn initialization_discarded(&self) -> bool {
        self.lease.op_kind == MajorOpKind::CreateWorkspace
            && self
                .discarded_initialization
                .as_ref()
                .is_some_and(|(id, fence)| id == &self.lease.op_id && *fence == self.lease.op_fence)
    }
}

impl WorkspaceEffectTarget {
    pub(super) fn from_parent(
        workspace: &Workspace,
        parent: &Sandbox,
    ) -> Result<Self, SandboxStoreError> {
        if workspace.sandbox_id != parent.id
            || workspace.owner != parent.owner
            || !parent.credential.delivered
            || parent.lifecycle.checkpoint_capture.is_some()
            || parent.retirement_archive_pending()
            || (parent.status != SandboxStatus::Active
                && !workspace.profile_bootstrap_is_ready(parent))
        {
            return Err(SandboxStoreError::Conflict);
        }
        let runtime = parent.runtime.as_ref().ok_or(SandboxStoreError::Conflict)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| {
                *generation > 0 && *generation == parent.lifecycle.runtime_generation_high_water
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let boot = runtime
            .boot_id
            .as_ref()
            .filter(|id| !id.is_empty())
            .ok_or(SandboxStoreError::Conflict)?;
        let home = parent
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(Self {
            runtime: runtime.runtime_id.clone(),
            generation,
            boot: boot.clone(),
            home,
        })
    }
}

impl Sandbox {
    /// Fence offline Workspace settlement to a retained, physically stopped home.
    pub fn workspace_offline_pause_fence(&self) -> Option<u64> {
        let lease = self.operation_lease()?;
        (self.status == SandboxStatus::Paused
            && self.runtime.is_none()
            && self.in_flight_operation().is_none()
            && self.lifecycle.runtime_provision.is_none()
            && self.lifecycle.checkpoint_capture.is_none()
            && !self.retirement_archive_pending()
            && self
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .is_some()
            && matches!(
                lease.op_kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            )
            && !lease.op_id.is_empty()
            && !lease.owner_member.is_empty()
            && lease.originating_fence() > 0
            && lease.originating_fence() <= lease.op_fence)
            .then_some(lease.op_fence)
    }
}

impl Workspace {
    /// Qualify the numbered admission before publishing Workspace removal.
    pub fn has_valid_removal_lease(&self, lease: &ActiveOpLease) -> bool {
        self.status == WorkspaceStatus::Removing
            && lease.op_kind == MajorOpKind::RemoveWorkspace
            && !lease.op_id.is_empty()
            && !lease.owner_member.is_empty()
            && (1..=lease.op_fence).contains(&lease.originating_fence())
    }

    /// Replace an expired removal whose effect never acquired a runtime target.
    /// Callers must prove absence of the target under the same write fence.
    pub fn restart_undispatched_removal(
        &self,
        previous: &ActiveOpLease,
        holder: &str,
        now_ms: i64,
    ) -> Option<ActiveOpLease> {
        if self.status != WorkspaceStatus::Removing
            || previous.op_kind != MajorOpKind::RemoveWorkspace
            || previous.deadline_at_ms > now_ms
        {
            return None;
        }
        ActiveOpLease::successor(
            Some(previous),
            format!("workspace:{}:remove-after:{}", self.id, previous.op_fence),
            MajorOpKind::RemoveWorkspace,
            holder.to_owned(),
            now_ms,
        )
    }

    /// Identify the root checkout and any Agent directories outside it.
    pub fn removal_directory_paths<'a>(
        &self,
        agents: impl IntoIterator<Item = &'a Agent>,
        worktrees: impl IntoIterator<Item = &'a Worktree>,
    ) -> Result<Vec<(String, String)>, SandboxStoreError> {
        let invalid = || SandboxStoreError::Corrupt("invalid Workspace removal directory".into());
        let valid_segment = |value: &str| {
            !matches!(value, "" | "." | "..")
                && !value.contains('/')
                && !value.chars().any(char::is_control)
        };
        if !valid_segment(self.id.as_str())
            || validate_workspace_name(&self.name).is_err()
            || self.path != format!("{SANDBOX_HOME}{}", self.name)
        {
            return Err(invalid());
        }
        for tree in worktrees {
            if tree
                .name
                .strip_prefix("wt-")
                .and_then(|number| number.parse::<u64>().ok())
                .is_none_or(|number| number == 0)
                || tree.path != format!("{}/.worktrees/{}", self.path, tree.name)
            {
                return Err(invalid());
            }
        }
        // The root tombstone covers the validated checkout descendants.
        let mut paths = vec![(self.id.to_string(), self.path.clone())];
        for agent in agents {
            let slot = agent.id.as_str();
            if !valid_segment(slot) {
                return Err(invalid());
            }
            paths.push((slot.to_owned(), format!("{SANDBOX_HOME}.cma/agents/{slot}")));
        }
        Ok(paths)
    }

    /// Select the next Agent operation while a Workspace removal holds its admitted victim set.
    pub fn removal_agent_action(parent: SandboxStatus, child: AgentStatus) -> Option<MajorOpKind> {
        use crate::sandbox::lifecycle::{
            admit, AdmissionDecision, AdmissionRequest, AdmissionState,
        };

        let requested = match (parent, child) {
            (SandboxStatus::Paused, AgentStatus::Deleting) => {
                return Some(MajorOpKind::DeleteAgent)
            }
            (SandboxStatus::Paused, status) if status != AgentStatus::Deleted => {
                AdmissionRequest::DeleteAgent(status)
            }
            (SandboxStatus::Active, AgentStatus::Stopped | AgentStatus::Failed) => {
                AdmissionRequest::DeleteAgent(child)
            }
            // The Removing Workspace owns this Stop even if the child
            // was already paused by an earlier parent operation.
            (SandboxStatus::Active, AgentStatus::Paused) => return Some(MajorOpKind::StopAgent),
            (SandboxStatus::Active, status) if status.is_live() => {
                AdmissionRequest::StopAgent(status)
            }
            _ => return None,
        };
        if !matches!(
            admit(AdmissionState::new(parent), requested),
            AdmissionDecision::Admit | AdmissionDecision::Preempt
        ) {
            return None;
        }
        match requested {
            AdmissionRequest::StopAgent(_) => Some(MajorOpKind::StopAgent),
            AdmissionRequest::DeleteAgent(_) => Some(MajorOpKind::DeleteAgent),
            _ => None,
        }
    }

    /// Allow the declared profile child to initialize once its parent has a bound runtime.
    pub fn profile_bootstrap_is_ready(&self, parent: &Sandbox) -> bool {
        let bootstrapping = match (&parent.status, &parent.origin) {
            (SandboxStatus::Provisioning, SandboxOrigin::Lifecycle { operation_id }) => {
                parent.accepts_lifecycle_bootstrap(operation_id)
            }
            (SandboxStatus::Provisioning, _) => true,
            _ => false,
        };
        bootstrapping
            && self.status == WorkspaceStatus::Preparing
            && self.sandbox_id == parent.id
            && self.owner == parent.owner
            && matches!(self.origin, WorkspaceOrigin::SandboxProfile { .. })
            && self.origin_matches_sandbox_profile(parent)
            && parent.credential.delivered
            && parent
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.receipt.is_some() && !home.released)
            && parent.runtime.as_ref().is_some_and(|binding| {
                let generation = parent.lifecycle.runtime_generation_high_water;
                generation > 0
                    && binding.provision_generation == Some(generation)
                    && binding
                        .boot_id
                        .as_ref()
                        .is_some_and(|boot| !boot.is_empty())
            })
    }
}

/// Exact receipts for a Workspace whose preparation completed before admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePreparationCompletion {
    pub prepare: layer3_adapter::WorkspaceReceipt,
    pub setup: layer3_adapter::SetupReceipt,
}

/// Durable workspace lifecycle discovery and lease fencing.
#[async_trait]
pub trait WorkspaceWorkerStore: Send + Sync {
    /// Read current custody and the fence that originally admitted the operation.
    async fn workspace_operation(
        &self,
        _workspace: &Workspace,
    ) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace operation custody is unavailable",
        ))
    }

    /// Convert an in-flight removal when the persisted parent proves it is offline.
    async fn settle_offline_workspace_work(
        &self,
        _workspace: &Workspace,
        _at: String,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Under the exact removal custody, stage the next child control or return final Agents.
    /// A pending child leaves the Workspace scheduled for another pass.
    async fn advance_workspace_removal_children(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace removal child control is unavailable",
        ))
    }

    /// Fence normal completion after the original operation budget expires.
    async fn fence_expired_workspace_effect(
        &self,
        _claimed: &Workspace,
        _lease: &ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace rollback is unavailable",
        ))
    }

    /// Bind the first effect to one parent incarnation across worker takeovers.
    async fn pin_workspace_effect_target(
        &self,
        _claimed: &Workspace,
        _lease: &ActiveOpLease,
        _parent: &Sandbox,
        _removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace effect target custody is unavailable",
        ))
    }

    /// Publish a verified initialization and its event under the same operation.
    async fn publish_workspace_initialization(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _initialized: Workspace,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace initialization publication is unavailable",
        ))
    }

    /// Publish failed initialization after the admitted effect has been cleared.
    async fn publish_workspace_initialization_discard(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace discard publication is unavailable",
        ))
    }

    /// Publish completion after the runtime confirms the requested removal.
    async fn publish_workspace_removal(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace removal publication is unavailable",
        ))
    }

    /// Carry the due record through claim so stale selections cannot claim a successor.
    async fn due_workspace_work_in(
        &self,
        _scope: &WorkScope<'_>,
        _now: &str,
        _after: Option<&ScopedCursor<WorkspaceDueKey>>,
        _limit: u16,
    ) -> Result<DuePage<Workspace, WorkspaceDueKey>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "scoped Workspace discovery is unavailable",
        ))
    }

    async fn claim_workspace_work_in(
        &self,
        _scope: &WorkScope<'_>,
        _candidate: &ScopedCandidate<Workspace>,
        _now: String,
        _lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "scoped Workspace claims are unavailable",
        ))
    }

    /// Carry the persistence adapter's publication context into dependent stores.
    /// The captured claim and monotonic validity remain in WorkAuthority.
    async fn scope_workspace_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        work.await
    }

    /// Exact durable preparation evidence for this admitted Workspace and current parent.
    /// The worker must independently inspect that runtime before publishing Ready.
    async fn prepared_workspace_completion(
        &self,
        _sandbox: &Sandbox,
        _workspace: &Workspace,
    ) -> Result<Option<WorkspacePreparationCompletion>, SandboxStoreError> {
        Ok(None)
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError>;
    /// Discover the next page in ascending due time and Workspace identity.
    async fn due_workspace_work_after(
        &self,
        now: &str,
        _after: Option<&WorkspaceDueKey>,
        limit: u16,
    ) -> Result<WorkspaceDuePage, SandboxStoreError> {
        Ok((self.due_workspace_work(now, limit).await?, None))
    }
    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError>;
    /// Keep the original holder/fence and revision; expired authority cannot be
    /// renewed. Durable implementations use server time, not the caller hint.
    async fn renew_workspace_work(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError>;
    async fn renew_workspace_authority(
        &self,
        _claimed: &Workspace,
        _now: &str,
        _requested_until: &str,
    ) -> Result<Option<super::WorkLeaseGrant>, SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }
}

#[cfg(test)]
pub(crate) mod tests;
