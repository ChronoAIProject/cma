use async_trait::async_trait;
use cma_sandbox_domain::workspace_bootstrap::{
    workspace_bootstrap_allows, BootstrapParent, BootstrapRuntime, BootstrapUse, BootstrapWorkspace,
};

use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use crate::ids::{WorkspaceId, WorktreeId};
use crate::profiles::validate_workspace_name;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::workspace::SANDBOX_HOME;
use crate::sandbox::{AgentStatus, SandboxStatus, Worktree};

use super::{
    Agent, Sandbox, SandboxStoreError, Workspace, WorkspaceEffectState, WorkspaceEffectTarget,
};

mod removal_lease;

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

pub(super) fn admit_workspace_effect(
    previous: Option<&WorkspaceEffectState>,
    workspace: &Workspace,
    kind: MajorOpKind,
    at: i64,
) -> Result<WorkspaceEffectState, SandboxStoreError> {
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
    Ok(cma_operation_runner::memory_effect::initial_memory_effect(
        lease,
    ))
}

impl WorkspaceEffectTarget {
    // formal: blocked — Project the actual receiver and Home attachment, then install the exact proved target. | Retained Home attachment and identity encoding | Bind the target to the admitted parent, current generation, exact boot and attached Home. | sandbox::store::memory::workspace_lifecycle::renewal_tests::workspace_renewal_expires_with_the_operation_and_fences_successors
    pub(super) fn from_parent(
        workspace: &Workspace,
        parent: &Sandbox,
    ) -> Result<Self, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::{
            create_workspace_memory_custody::MemoryWorkspaceCustodyError,
            create_workspace_memory_target::{
                memory_workspace_receiver, memory_workspace_receiver_identity,
                MemoryReceiver, MemoryRuntimeBinding,
            },
        };
        let receiver = memory_workspace_receiver(
            workspace.workspace_parent_policy(parent),
            parent.runtime.as_ref().map(|runtime| MemoryRuntimeBinding {
                runtime: &runtime.runtime_id,
                generation: runtime.provision_generation,
                boot: runtime.boot_id.as_deref(),
            }),
            parent.lifecycle.home.as_ref(),
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let target = memory_workspace_receiver_identity(MemoryReceiver {
            runtime: receiver.runtime,
            generation: receiver.generation,
            boot: receiver.boot,
            home: receiver.home.attachment().map(|attachment| attachment.identity()),
        })
        .map_err(|error| match error {
            MemoryWorkspaceCustodyError::Conflict => SandboxStoreError::Conflict,
            MemoryWorkspaceCustodyError::Observation(error) => SandboxStoreError::Corrupt(error.to_string()),
        })?;
        Ok(Self {
            runtime: target.runtime.to_owned(),
            generation: target.generation,
            boot: target.boot.to_owned(),
            home: target.home,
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
            paths.push((
                slot.to_owned(),
                format!("{SANDBOX_HOME}.cma/agents/{slot}/home"),
            ));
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
    // formal: blocked — Qualify only the preparing child for mutation. | cross-crate call | Sandbox Domain proves workspace_bootstrap_allows. This function asks for the Prepare use. | sandbox::store::workspace_worker::tests::provisioning_profile_workspace_requires_its_declared_slot_and_bound_runtime
    pub fn profile_bootstrap_is_ready(&self, parent: &Sandbox) -> bool {
        workspace_bootstrap_allows(
            parent.workspace_bootstrap_parent(),
            self.workspace_bootstrap_child(),
            parent.workspace_bootstrap_runtime(),
            BootstrapUse::Prepare,
        )
    }

    /// A settled child may inspect the same runtime on replay, without admitting another Prepare.
    // formal: blocked — Qualify the preparing or settled child for inspection. | cross-crate call | Sandbox Domain proves workspace_bootstrap_allows. This function asks for the Inspect use. | sandbox::store::workspace_worker::tests::provisioning_profile_workspace_requires_its_declared_slot_and_bound_runtime
    pub fn profile_bootstrap_runtime_matches(&self, parent: &Sandbox) -> bool {
        workspace_bootstrap_allows(
            parent.workspace_bootstrap_parent(),
            self.workspace_bootstrap_child(),
            parent.workspace_bootstrap_runtime(),
            BootstrapUse::Inspect,
        )
    }

    // formal: no decision — Borrow the policy evidence for an ordinary Workspace attempt from the observed parent and child.
    pub fn workspace_parent_policy<'a>(
        &'a self,
        parent: &'a Sandbox,
    ) -> cma_operation_runner::fenced_timeout::create_workspace_runtime::WorkspaceParentPolicy<'a>
    {
        cma_operation_runner::fenced_timeout::create_workspace_runtime::WorkspaceParentPolicy {
            parent: parent.workspace_bootstrap_parent(),
            child: self.workspace_bootstrap_child(),
            runtime: parent.workspace_bootstrap_runtime(),
            capturing: parent.lifecycle.checkpoint_capture.is_some(),
            archive_pending: parent.retirement_archive_pending(),
        }
    }

    // formal: no decision — Project the stored Workspace bootstrap fields.
    pub fn workspace_bootstrap_child(&self) -> BootstrapWorkspace<'_> {
        BootstrapWorkspace {
            sandbox_id: self.sandbox_id.as_str(),
            owner: self.owner.as_str(),
            status: self.status,
            profile_slot: self.bootstrap_profile_slot(),
            profile_id: self.profile.id.as_str(),
            profile_revision: self.profile.revision,
            has_work_lease: self.work.lease.is_some(),
            failed: self.failed.is_some(),
            removed: self.removed_at.is_some(),
        }
    }
}

impl Sandbox {
    // formal: no decision — Borrow the stored Sandbox bootstrap fields.
    pub fn workspace_bootstrap_parent(&self) -> BootstrapParent<'_> {
        BootstrapParent {
            sandbox_id: self.id.as_str(),
            owner: self.owner.as_str(),
            status: self.status,
            lifecycle: self.lifecycle_bootstrap_observation(),
            profiles: &self.profile.content.workspace_profiles,
            credential_delivered: self.credential.delivered,
        }
    }

    // formal: no decision — Project the recorded receiver generation, boot and Home presence.
    fn workspace_bootstrap_runtime(&self) -> BootstrapRuntime<'_> {
        BootstrapRuntime {
            high_water: self.lifecycle.runtime_generation_high_water,
            binding: self
                .runtime
                .as_ref()
                .map(|binding| (binding.provision_generation, binding.boot_id.as_deref())),
            home: self
                .lifecycle
                .home
                .as_ref()
                .map(|home| (home.receipt.is_some(), home.released)),
        }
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

    /// Reconcile a pinned initialization before contacting the current Runtime.
    /// An interrupted result is returned after its terminal write commits.
    async fn reconcile_workspace_initialization(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
        at: &str,
        adapter: &dyn layer3_adapter::SandboxAdapter,
        deployment: &str,
    ) -> Result<
        cma_operation_runner::workspace::displacement::WorkspaceDisplacement,
        SandboxStoreError,
    >;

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

    /// Capture a qualified native Pod beside the initialization pin when available.
    // formal: blocked — Forward the original claim, lease and parent to the ordinary effect pin. | Async Store port | The default forwards the exact values with no removal victims. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::workspace_recovery_without_physical_stop_does_not_dispatch_to_a_successor
    async fn pin_workspace_initialization_target(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
        parent: &Sandbox,
        _pod: Option<&layer3_adapter::RetainedRuntimePod>,
    ) -> Result<(), SandboxStoreError> {
        self.pin_workspace_effect_target(claimed, lease, parent, &[])
            .await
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
