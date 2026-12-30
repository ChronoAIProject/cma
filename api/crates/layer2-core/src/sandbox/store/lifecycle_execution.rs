mod agents;
use agents::{validate_agent_change, validate_checkpoint_agents};

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;

use crate::ids::{AgentId, SandboxId, SubjectId, WorkspaceId};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, RuntimeBinding, Sandbox, SandboxCheckpointRef, SandboxEventKind,
    SandboxStatus,
};
use crate::seconds_from_rfc3339;

use super::lifecycle_agent_validation::validate_lifecycle_agent_phase;
use super::lifecycle_execution_validation::{
    checkpoint_sandbox_advanced, lifecycle_sandbox_advanced,
};
use super::{
    Page, PageRequest, SandboxEventStore, SandboxStore, SandboxStoreError, SandboxTransactionStore,
    SandboxWorkerStore, MAX_AGENT_LOG_BATCH_SIZE,
};

pub const MAX_SANDBOX_LIFECYCLE_AGENTS: usize = 256;
pub const MAX_SANDBOX_LIFECYCLE_EVENTS: usize = MAX_SANDBOX_LIFECYCLE_AGENTS + 1;

/// Build the Paused parent from a confirmed retained-runtime stop. The store
/// checks custody and commits the corresponding command and event outcomes.
// formal: core — Project the current parent into the proved generation decision and construct its exact Paused postimage. | fenced_timeout::revive_rules::revive_rollback_publication
pub fn prepare_retained_revive_rollback(
    current: &Sandbox,
    source: RuntimeBinding,
    home_identity: &str,
    stopped_generation: u64,
    attempt_generation: u64,
    at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_rollback_publication, ReviveRollbackBinding, ReviveRollbackParent,
        ReviveRollbackPublication, ReviveRollbackSource,
    };

    // formal: no decision — Borrow the five retained binding fields in their original types.
    fn binding_view(binding: &RuntimeBinding) -> ReviveRollbackBinding<'_> {
        ReviveRollbackBinding {
            runtime_id: &binding.runtime_id,
            image: &binding.runtime_version,
            boot: binding.boot_id.as_deref(),
            generation: binding.provision_generation,
            bound_at: &binding.bound_at,
        }
    }

    let publication = revive_rollback_publication(
        ReviveRollbackParent {
            status: current.status,
            runtime_bound: current.runtime.is_some(),
            updated_at: seconds_from_rfc3339(&current.updated_at),
            binding: current
                .lifecycle
                .suspended_runtime
                .as_deref()
                .map(binding_view),
            home: current
                .retained_home_recovery()
                .map(|home| home.home_identity.as_str()),
        },
        ReviveRollbackSource {
            binding: binding_view(&source),
            home: home_identity,
            stopped_generation,
            attempt_generation,
        },
        seconds_from_rfc3339(at),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let mut next = current.clone();
    if let ReviveRollbackPublication::AdvanceSource(generation) = publication {
        let mut suspended = source;
        suspended.provision_generation = Some(generation);
        suspended.boot_id = None;
        next.lifecycle.suspended_runtime = Some(Box::new(suspended));
        if let Some(home) = next.lifecycle.home_recovery.as_mut() {
            home.source_generation = generation;
        }
    }
    next.lifecycle.runtime_provision = None;
    next.fail_followup_runtime_update(
        crate::sandbox::TypedFailure {
            class: "runtime_update_failed".into(),
            detail: "the runtime revive before image update did not complete".into(),
        },
        at.to_owned(),
    );
    next.hydrate_pending_followup_update(None)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    next.transition(SandboxStatus::Paused, at.to_owned(), None)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(next)
}

/// Permanent exclusions verified by the store against the current restore
/// parent. Old checkpoint/import bytes must not reopen these child paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredAgentRuntimePaths {
    pub agent_id: AgentId,
    pub workspace_id: WorkspaceId,
    pub workspace_name: String,
    pub worktree_name: String,
    pub authority_fence: u64,
}

/// One bounded atomic read of every permanent restore exclusion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetiredRuntimeCleanupPlan {
    pub agents: Vec<RetiredAgentRuntimePaths>,
    pub workspaces: Vec<RetiredWorkspaceRuntimePath>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredWorkspaceRuntimePath {
    pub workspace_id: WorkspaceId,
    pub workspace_name: String,
    pub workspace_created_at: String,
    pub cleanup_receipt_id: String,
    pub cleanup_sha256: String,
    pub removal_request_sha256: String,
}

/// Exact persisted authority a lifecycle side effect was observed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxMutationGuard {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub expected_revision: u64,
    pub status: SandboxStatus,
    pub op_lease: Option<ActiveOpLease>,
    pub runtime: Option<RuntimeBinding>,
    pub background_checkpoint: Option<Box<crate::sandbox::SandboxBackgroundCheckpoint>>,
    pub checkpoint_epoch_high_water: u64,
}

impl SandboxMutationGuard {
    pub fn capture(sandbox: &Sandbox) -> Self {
        Self {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            expected_revision: sandbox.revision,
            status: sandbox.status,
            op_lease: sandbox.operation_lease().cloned(),
            runtime: sandbox.runtime.clone(),
            background_checkpoint: sandbox.lifecycle.background_checkpoint.clone(),
            checkpoint_epoch_high_water: sandbox.lifecycle.checkpoint_epoch_high_water,
        }
    }

    /// Content comparison only. Durable writers must also fence live authority
    /// at the write; an extended expiry cannot substitute another holder/fence.
    pub fn matches(&self, sandbox: &Sandbox) -> bool {
        self.sandbox_id == sandbox.id
            && self.owner == sandbox.owner
            && self.expected_revision == sandbox.revision
            && self.status == sandbox.status
            && match (self.op_lease.as_ref(), sandbox.operation_lease()) {
                (Some(original), Some(current))
                    if current.lease_until_ms >= original.lease_until_ms =>
                {
                    let mut renewed = original.clone();
                    renewed.lease_until_ms = current.lease_until_ms;
                    renewed == *current
                }
                (None, None) => true,
                _ => false,
            }
            && self.runtime == sandbox.runtime
            && self.background_checkpoint == sandbox.lifecycle.background_checkpoint
            && self.checkpoint_epoch_high_water == sandbox.lifecycle.checkpoint_epoch_high_water
    }
}

/// Atomic publication of one complete whole-sandbox checkpoint.
#[derive(Debug, Clone)]
pub struct SandboxCheckpointMutation {
    pub guard: SandboxMutationGuard,
    pub agents: Vec<SandboxCheckpointAgentGuard>,
    /// A checkpoint read from an immutable snapshot may finish after live
    /// Agent rows advance. Such publication fences the current Sandbox only;
    /// the captured Agent set belongs to the snapshot and is intentionally not
    /// compared with today's rows.
    pub nonblocking: bool,
    pub checkpoint: SandboxCheckpointRef,
    pub sandbox: Sandbox,
    pub appended_at: String,
}

/// The exact durable conversation position observed during checkpoint capture.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SandboxCheckpointAgentGuard {
    pub agent_id: AgentId,
    pub revision: u64,
    pub last_seq: u64,
}

impl SandboxCheckpointAgentGuard {
    pub fn capture(agent: &Agent) -> Self {
        Self {
            agent_id: agent.id.clone(),
            revision: agent.revision,
            last_seq: agent.conversation.last_seq,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxLifecycleAgentScope {
    Touched,
    AllLive,
    RestoreParticipants,
}

/// One agent row and its gap-free log additions in a sandbox lifecycle commit.
#[derive(Debug, Clone)]
pub struct SandboxLifecycleAgentMutation {
    pub expected_revision: u64,
    pub agent: Agent,
    pub logs: Vec<AgentLogKind>,
}

/// One all-or-nothing sandbox phase publication, optionally with agent rows.
#[derive(Debug, Clone)]
pub struct SandboxLifecycleMutation {
    pub guard: SandboxMutationGuard,
    pub sandbox: Sandbox,
    pub agents: Vec<SandboxLifecycleAgentMutation>,
    pub agent_scope: SandboxLifecycleAgentScope,
    pub appended_at: String,
    pub events: Vec<SandboxEventKind>,
}

#[async_trait]
pub trait SandboxLifecycleExecutionStore: Send + Sync {
    /// Implementations with Workspace exclusions must read both sets within
    /// the same transaction and validate the exact current lifecycle parent.
    async fn retired_runtime_cleanup_plan(
        &self,
        sandbox: &Sandbox,
    ) -> Result<RetiredRuntimeCleanupPlan, SandboxStoreError> {
        Ok(RetiredRuntimeCleanupPlan {
            agents: self.retired_agent_runtime_paths(sandbox).await?,
            workspaces: Vec::new(),
        })
    }

    /// Stores admitting exact child removal override this method and retain
    /// tombstones independently of Agent/checkpoint history retention.
    async fn retired_agent_runtime_paths(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Vec<RetiredAgentRuntimePaths>, SandboxStoreError> {
        Ok(Vec::new())
    }

    async fn sandbox_agents(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError>;

    async fn publish_sandbox_checkpoint(
        &self,
        mutation: SandboxCheckpointMutation,
    ) -> Result<(), SandboxStoreError>;

    async fn commit_sandbox_lifecycle(
        &self,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError>;

    async fn reopen_refusal_snapshot(
        &self,
        _id: &crate::AgentId,
    ) -> Result<Option<super::AgentMessageSnapshot>, SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }

    async fn park_sandbox_reopen_refusal(
        &self,
        _mutation: SandboxLifecycleMutation,
        _fence: super::ReopenRefusalFence,
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }
}

pub trait SandboxLifecycleStore:
    SandboxStore
    + super::WorkspaceStore
    + super::WorktreeStore
    + SandboxEventStore
    + SandboxTransactionStore
    + SandboxWorkerStore
    + SandboxLifecycleExecutionStore
{
}

impl<T> SandboxLifecycleStore for T where
    T: SandboxStore
        + super::WorkspaceStore
        + super::WorktreeStore
        + SandboxEventStore
        + SandboxTransactionStore
        + SandboxWorkerStore
        + SandboxLifecycleExecutionStore
{
}

#[doc(hidden)]
pub fn validate_checkpoint_mutation(
    current: &Sandbox,
    agents: &[(Agent, u64)],
    mutation: &SandboxCheckpointMutation,
) -> Result<(), SandboxStoreError> {
    validate_guard(current, &mutation.guard)?;
    validate_next_sandbox(current, &mutation.sandbox, &mutation.appended_at)?;
    mutation
        .checkpoint
        .validate()
        .map_err(|_| invalid("checkpoint reference is invalid"))?;
    let advanced = if mutation.nonblocking {
        if !agents.is_empty() || !mutation.agents.is_empty() {
            return Err(SandboxStoreError::Conflict);
        }
        checkpoint_sandbox_advanced(
            current,
            &mutation.sandbox,
            &mutation.checkpoint,
            &mutation.appended_at,
        )
    } else {
        let capture = current
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let custody = capture
            .work
            .lease
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let live = agents.iter().filter(|(agent, _)| agent.status.is_live());
        let expected = live
            .clone()
            .map(|(agent, _)| SandboxCheckpointAgentGuard::capture(agent))
            .collect::<BTreeSet<_>>();
        let supplied = mutation.agents.iter().cloned().collect::<BTreeSet<_>>();
        if live.count() != expected.len()
            || supplied.len() != mutation.agents.len()
            || supplied != expected
        {
            return Err(SandboxStoreError::Conflict);
        }
        if agents.iter().any(|(agent, last_seq)| {
            agent.status.is_live() && agent.conversation.last_seq != *last_seq
        }) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let rows = agents
            .iter()
            .map(|(agent, _)| agent.clone())
            .collect::<Vec<_>>();
        validate_checkpoint_agents(current, &rows, &mutation.checkpoint)?;
        let mut expected = current.clone();
        expected
            .publish_captured_checkpoint(
                mutation.checkpoint.clone(),
                &custody.holder,
                custody.fence,
                mutation.appended_at.clone(),
            )
            .is_ok()
            && expected == mutation.sandbox
    };
    if !advanced {
        return Err(invalid(
            "checkpoint publication changed unrelated sandbox state",
        ));
    }
    Ok(())
}

#[doc(hidden)]
pub fn validate_lifecycle_mutation(
    current: &Sandbox,
    agents: &[(Agent, u64)],
    mutation: &SandboxLifecycleMutation,
) -> Result<(), SandboxStoreError> {
    validate_guard(current, &mutation.guard)?;
    if current.lifecycle.background_checkpoint != mutation.sandbox.lifecycle.background_checkpoint
        || current.lifecycle.checkpoint_epoch_high_water
            != mutation.sandbox.lifecycle.checkpoint_epoch_high_water
    {
        return super::background_checkpoint::validate_background_mutation(current, mutation);
    }
    if current.lifecycle.checkpoint_capture.is_some()
        || mutation.sandbox.lifecycle.checkpoint_capture.is_some()
    {
        return super::checkpoint_capture::validate_capture_mutation(current, agents, mutation);
    }
    validate_next_sandbox(current, &mutation.sandbox, &mutation.appended_at)?;
    if mutation.agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS
        || mutation.events.len() > MAX_SANDBOX_LIFECYCLE_EVENTS
        || !lifecycle_sandbox_advanced(current, &mutation.sandbox, &mutation.appended_at)
    {
        return Err(invalid(
            "sandbox lifecycle mutation is not bounded or ordered",
        ));
    }
    if current
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .is_some_and(|state| state.proof.boot_id.is_none())
        && !agents.is_empty()
        && mutation.sandbox.lifecycle != current.lifecycle
    {
        return Err(SandboxStoreError::Conflict);
    }
    if mutation.sandbox.lifecycle.runtime_provision != current.lifecycle.runtime_provision {
        if let Some(reservation) = mutation.sandbox.lifecycle.runtime_provision.as_ref() {
            if agents.iter().any(|(agent, _)| {
                agent.status.is_live()
                    && agent
                        .conversation
                        .runtime_generation
                        .is_some_and(|generation| generation >= reservation.generation)
            }) {
                return Err(SandboxStoreError::Conflict);
            }
        }
    }

    let current_by_id = agents
        .iter()
        .map(|(agent, last_seq)| (agent.id.clone(), (agent, *last_seq)))
        .collect::<BTreeMap<_, _>>();
    if current_by_id.len() != agents.len()
        || agents
            .iter()
            .any(|(agent, _)| agent.sandbox_id != current.id || agent.owner != current.owner)
    {
        return Err(SandboxStoreError::Corrupt(
            "stored lifecycle agent lineage is inconsistent".into(),
        ));
    }

    let mut touched = BTreeSet::new();
    for change in &mutation.agents {
        if !touched.insert(change.agent.id.clone()) {
            return Err(invalid("lifecycle agent mutation contains a duplicate"));
        }
        let (stored, actual_last_seq) = current_by_id
            .get(&change.agent.id)
            .copied()
            .ok_or(SandboxStoreError::NotFound)?;
        validate_agent_change(
            current,
            stored,
            actual_last_seq,
            change,
            &mutation.appended_at,
            &mutation.events,
        )?;
    }

    if mutation.agent_scope != SandboxLifecycleAgentScope::Touched {
        let live = agents
            .iter()
            .filter(|(agent, _)| match mutation.agent_scope {
                SandboxLifecycleAgentScope::AllLive => agent.status.is_live(),
                SandboxLifecycleAgentScope::RestoreParticipants => current.restores_agent(agent),
                SandboxLifecycleAgentScope::Touched => unreachable!(),
            })
            .map(|(agent, _)| agent.id.clone())
            .collect::<BTreeSet<_>>();
        if live != touched {
            return Err(SandboxStoreError::Conflict);
        }
    }
    validate_lifecycle_agent_phase(current, agents, mutation, &touched)?;
    Ok(())
}

fn validate_guard(
    current: &Sandbox,
    guard: &SandboxMutationGuard,
) -> Result<(), SandboxStoreError> {
    if guard.matches(current) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

fn validate_next_sandbox(
    current: &Sandbox,
    next: &Sandbox,
    appended_at: &str,
) -> Result<(), SandboxStoreError> {
    let next_revision = current
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    if next.id != current.id
        || next.owner != current.owner
        || next.revision != next_revision
        || next.updated_at != appended_at
        || seconds_from_rfc3339(appended_at).is_none()
        || next.name != current.name
        || next.origin != current.origin
        || next.profile != current.profile
        || next.lifecycle.runtime_migration_admission
            != current.lifecycle.runtime_migration_admission
        || !super::lifecycle_execution_validation::custom_authority_preserved(current, next)
        || next.limits != current.limits
        || next.created_at != current.created_at
        || !keeps_operation_custody(current, next)
        || next.work.execution != current.work.execution
    {
        return Err(invalid(
            "sandbox lifecycle mutation changed immutable state",
        ));
    }
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn keeps_operation_custody(current: &Sandbox, next: &Sandbox) -> bool {
    if current.operation_lease() == next.operation_lease() {
        return true;
    }
    if let Some(lease) = current.in_flight_operation().filter(|lease| {
        lease.op_kind == MajorOpKind::UpdateSandboxImage
            && lease.phase == OpExecPhase::Executing
            && next.status == SandboxStatus::Rotating
    }) {
        let mut rollback = lease.clone();
        rollback.phase = OpExecPhase::FencingRollback;
        return next.in_flight_operation() == Some(&rollback);
    }
    current.status == SandboxStatus::Active
        && next.status == SandboxStatus::Pausing
        && next.in_flight_operation().is_some_and(|lease| {
            current
                .validate_operation_successor(lease, MajorOpKind::PauseSandbox)
                .is_ok()
        })
}

const fn invalid(detail: &'static str) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(detail)
}
