//! Read-only capacity recovery preflight. This does not authorize adoption.
//!
//! Callers must authorize access and capture all four records coherently. A
//! candidate still needs validated source history, exact effect receipts, both
//! durable gates and write fences in the segment writer's admission transaction.

use serde::{Deserialize, Serialize};

use super::lifecycle::{MajorOpKind, OpExecPhase};
use super::store::{AgentMessageCheckpoint, AGENT_LOG_CAPACITY_FAILURE};
use super::{
    Agent, AgentLogEntry, AgentStatus, RuntimeBinding, Sandbox, SandboxStatus, Workspace,
    WorkspaceStatus, Worktree, WorktreeStatus,
};
use crate::seconds_from_rfc3339;

pub mod activation;
pub mod commands;
pub mod ports;
pub mod preflight;
pub mod service;
pub mod state;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapacityRecoveryDisposition {
    /// Metadata permits bounded evidence inspection, not an admission or Ready.
    EvidenceRequired,
    /// Candidate for the original publication, subject to writer capacity and
    /// receipt proof. Never replace its operation/effect identities.
    ContinueOriginalWork,
    ParentRecoveryRequired,
    ParentNotReady,
    CleanupOnly,
    TerminalPreserved,
    LeaseActive,
    NotCapacityFailure,
    LineageMismatch,
    InvalidState,
    NativeIdentityRequired,
    HomeIdentityRequired,
    OpenReceiptRequired,
    EffectReconciliationRequired,
    FailureEvidenceMismatch,
    SourceChanged,
}

pub struct CapacityRecoveryContext<'a> {
    pub agent: &'a Agent,
    pub sandbox: &'a Sandbox,
    pub workspace: &'a Workspace,
    pub worktree: &'a Worktree,
}

/// A transient domain proposal, not a durable receipt or a source-integrity
/// certificate. The writer must validate the captured prefix/format/physical
/// limits and persist this proposal with gates, successor and recovery work in
/// one transaction. In particular, persisting only `fenced_agent` is invalid.
#[derive(Debug, Clone)]
pub struct CapacityRecoveryPlan {
    source: Agent,
    original_failure: AgentLogEntry,
    sandbox_revision: u64,
    workspace_revision: u64,
    worktree_revision: u64,
    runtime: RuntimeBinding,
    home_identity: String,
    admitted_at: String,
}

impl CapacityRecoveryPlan {
    pub fn source(&self) -> &Agent {
        &self.source
    }

    pub fn original_failure(&self) -> &AgentLogEntry {
        &self.original_failure
    }

    pub fn admitted_at(&self) -> &str {
        &self.admitted_at
    }

    /// Fresh time checks expired leases; the admitted proposal and timestamp
    /// remain identical across known-aborted retries. Unknown commit requires
    /// the writer's exact receipt reconciliation before planning another write.
    pub fn fenced_agent(
        &self,
        context: &CapacityRecoveryContext<'_>,
        now: &str,
    ) -> Result<Agent, CapacityRecoveryDisposition> {
        use CapacityRecoveryDisposition as D;
        let disposition = context.classify(now);
        if disposition != D::EvidenceRequired {
            return Err(disposition);
        }
        if context.agent != &self.source
            || context.sandbox.revision != self.sandbox_revision
            || context.workspace.revision != self.workspace_revision
            || context.worktree.revision != self.worktree_revision
            || context.sandbox.runtime.as_ref() != Some(&self.runtime)
            || home_identity(context.sandbox).as_deref() != Some(&self.home_identity)
            || seconds_from_rfc3339(now) < seconds_from_rfc3339(&self.admitted_at)
        {
            return Err(D::SourceChanged);
        }
        let mut next = self.source.clone();
        next.revision = next.revision.checked_add(1).ok_or(D::InvalidState)?;
        next.work.next_fence = next.work.next_fence.checked_add(1).ok_or(D::InvalidState)?;
        next.hydrate_operation_lease(None);
        next.updated_at = self.admitted_at.clone();
        // Do not schedule PublishConnection or DispatchFirstMessage here.
        // S4's atomic admission carries separate non-ready recovery work.
        Ok(next)
    }
}

impl CapacityRecoveryContext<'_> {
    /// Build from the exact original failure row in the caller's validated
    /// captured prefix. Point-row shape alone does not prove source integrity.
    pub fn plan(
        &self,
        original_failure: &AgentLogEntry,
        at: &str,
    ) -> Result<CapacityRecoveryPlan, CapacityRecoveryDisposition> {
        self.plan_with_evidence(original_failure, None, at)
    }

    /// A conversation settlement keeps the final status row as the request
    /// anchor. The preceding typed failure and the private receipt prove why
    /// this precise turn closed. Read the start and appended rows from the
    /// same captured prefix as the anchor.
    pub fn plan_conversation(
        &self,
        anchor: &AgentLogEntry,
        checkpoint: &AgentMessageCheckpoint,
        entries: &[AgentLogEntry],
        at: &str,
    ) -> Result<CapacityRecoveryPlan, CapacityRecoveryDisposition> {
        self.plan_with_evidence(anchor, Some((checkpoint, entries)), at)
    }

    fn plan_with_evidence(
        &self,
        original_failure: &AgentLogEntry,
        conversation: Option<(&AgentMessageCheckpoint, &[AgentLogEntry])>,
        at: &str,
    ) -> Result<CapacityRecoveryPlan, CapacityRecoveryDisposition> {
        use CapacityRecoveryDisposition as D;
        let disposition = self.classify(at);
        if disposition != D::EvidenceRequired {
            return Err(disposition);
        }
        let agent = self.agent;
        if original_failure.agent_id != agent.id
            || original_failure.seq != agent.conversation.last_seq
            || original_failure.seq < 2
            || match conversation {
                Some((checkpoint, entries)) => {
                    !self.matches_conversation_failure(original_failure, checkpoint, entries)
                }
                None => {
                    original_failure.kind.capacity_recovery_failure().as_deref()
                        != agent.failure.as_ref()
                }
            }
            || seconds_from_rfc3339(&original_failure.appended_at).is_none_or(|stamp| {
                Some(stamp) < seconds_from_rfc3339(&agent.created_at)
                    || Some(stamp) > seconds_from_rfc3339(&agent.updated_at)
            })
        {
            return Err(D::FailureEvidenceMismatch);
        }
        Ok(CapacityRecoveryPlan {
            source: agent.clone(),
            original_failure: original_failure.clone(),
            sandbox_revision: self.sandbox.revision,
            workspace_revision: self.workspace.revision,
            worktree_revision: self.worktree.revision,
            runtime: self
                .sandbox
                .runtime
                .clone()
                .ok_or(D::NativeIdentityRequired)?,
            home_identity: home_identity(self.sandbox).ok_or(D::HomeIdentityRequired)?,
            admitted_at: at.into(),
        })
    }

    fn matches_conversation_failure(
        &self,
        anchor: &AgentLogEntry,
        checkpoint: &AgentMessageCheckpoint,
        entries: &[AgentLogEntry],
    ) -> bool {
        use super::AgentLogKind;
        let Some((start, appended)) = entries.split_first() else {
            return false;
        };
        let [prefix @ .., failed, status] = appended else {
            return false;
        };
        let AgentLogKind::TurnFailed {
            turn_sequence,
            failure,
        } = &failed.kind
        else {
            return false;
        };
        let agent = self.agent;
        checkpoint.validate().is_ok()
            && checkpoint.matches(agent)
            && checkpoint.active_turn.is_none()
            && checkpoint.assembly == super::AgentMessageAssembly::default()
            && checkpoint.outcome.turn_closed
            && checkpoint.outcome.appended == appended
            && status == anchor
            && matches!(
                status.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Working | AgentStatus::WaitingApproval,
                    to: AgentStatus::Failed,
                }
            )
            && failure.class == AGENT_LOG_CAPACITY_FAILURE
            && Some(failure) == agent.failure.as_ref()
            && start.agent_id == agent.id
            && start.seq == *turn_sequence
            && start.seq > 0
            && start.seq < appended[0].seq
            && matches!(start.kind, AgentLogKind::TurnStarted { turn_sequence, .. }
                if turn_sequence == start.seq)
            && seconds_from_rfc3339(&start.appended_at).is_some_and(|stamp| {
                Some(stamp) >= seconds_from_rfc3339(&agent.created_at)
                    && Some(stamp) <= seconds_from_rfc3339(&anchor.appended_at)
            })
            && anchor.appended_at == agent.updated_at
            && appended
                .iter()
                .all(|row| row.agent_id == agent.id && row.appended_at == anchor.appended_at)
            && prefix.iter().all(|row| {
                matches!(
                    row.kind,
                    AgentLogKind::Usage { .. }
                        | AgentLogKind::UsageUpdated { .. }
                        | AgentLogKind::AgentMessage { .. }
                        | AgentLogKind::FirstMessageChanged { .. }
                )
            })
    }

    pub fn classify(&self, now: &str) -> CapacityRecoveryDisposition {
        use CapacityRecoveryDisposition as D;
        let Self {
            agent,
            sandbox,
            workspace,
            worktree,
        } = self;
        // Check lineage before returning any parent-derived disposition.
        if !self.same_lineage() {
            return D::LineageMismatch;
        }
        if matches!(agent.status, AgentStatus::Stopped | AgentStatus::Deleted) {
            return D::TerminalPreserved;
        }
        if agent.requested_stop_reason.is_some()
            || agent.stop_reason.is_some()
            || agent.stopped_at.is_some()
            || agent.deleted_at.is_some()
            || agent.work.cleanup_not_before.is_some()
            || matches!(agent.status, AgentStatus::Stopping | AgentStatus::Deleting)
            || agent.operation_lease().is_some_and(|lease| {
                matches!(
                    lease.op_kind,
                    MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
                ) || lease.phase == OpExecPhase::FencingRollback
            })
            || matches!(
                sandbox.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            )
            || sandbox.retired_at.is_some()
            || matches!(
                workspace.status,
                WorkspaceStatus::Removing | WorkspaceStatus::Removed
            )
            || workspace.removed_at.is_some()
            || matches!(
                worktree.status,
                WorktreeStatus::Removing | WorktreeStatus::Removed
            )
        {
            return D::CleanupOnly;
        }
        let lease = agent.operation_lease();
        let failed = agent.status == AgentStatus::Failed
            && agent
                .failure
                .as_ref()
                .is_some_and(|failure| failure.class == AGENT_LOG_CAPACITY_FAILURE)
            && lease.is_none_or(|lease| lease.op_kind == MajorOpKind::StartAgent);
        let pending = agent.failure.is_none()
            && lease.is_some_and(|lease| lease.op_kind == MajorOpKind::StartAgent)
            && matches!(
                agent.status,
                AgentStatus::Starting
                    | AgentStatus::Ready
                    | AgentStatus::Working
                    | AgentStatus::WaitingApproval
            );
        if !failed && !pending {
            return D::NotCapacityFailure;
        }
        let Some(now) = seconds_from_rfc3339(now) else {
            return D::InvalidState;
        };
        if agent.revision == 0
            || agent.revision == u64::MAX
            || agent.work.next_fence == 0
            || agent.work.next_fence == u64::MAX
            || agent.conversation.last_seq == 0
            || agent.conversation.last_seq == u64::MAX
            || sandbox.revision == 0
            || workspace.revision == 0
            || worktree.revision == 0
            || agent.creation_key.trim().is_empty()
            || agent.creation_key.len() > 256
            || !valid_sha256(&agent.creation_fingerprint)
            || [
                agent.created_at.as_str(),
                agent.updated_at.as_str(),
                agent.work.ready_at.as_str(),
                sandbox.updated_at.as_str(),
                workspace.created_at.as_str(),
            ]
            .iter()
            .any(|at| seconds_from_rfc3339(at).is_none_or(|at| at > now))
            || agent.validate_conversation().is_err()
        {
            return D::InvalidState;
        }
        if sandbox.status == SandboxStatus::Failed
            || workspace.status == WorkspaceStatus::Failed
            || worktree.status == WorktreeStatus::Failed
        {
            return D::ParentRecoveryRequired;
        }
        if sandbox.status != SandboxStatus::Active
            || workspace.status != WorkspaceStatus::Ready
            || worktree.status != WorktreeStatus::Ready
            || !sandbox.credential.delivered
            || sandbox.lifecycle.checkpoint_capture.is_some()
            || sandbox.lifecycle.runtime_provision.is_some()
            || sandbox.lifecycle.home_recovery.is_some()
            || sandbox.lifecycle.unpublished_recovery.is_some()
            || sandbox.lifecycle.failed_provision.is_some()
        {
            return D::ParentNotReady;
        }
        if let Some(lease) = lease {
            if lease.owner_member.trim().is_empty()
                || lease.op_id.trim().is_empty()
                || lease.originating_fence() == 0
                || lease.originating_fence() > lease.op_fence
                || lease.deadline_at_ms <= 0
                || lease.lease_until_ms < 0
                || lease.op_fence != agent.operation_fence()
            {
                return D::InvalidState;
            }
            let Some(now_ms) = now
                .checked_mul(1_000)
                .and_then(|milliseconds| i64::try_from(milliseconds).ok())
            else {
                return D::InvalidState;
            };
            if now_ms < lease.lease_until_ms {
                return D::LeaseActive;
            }
        }
        // A parent lease is settled by its owner, even when its time has passed.
        if sandbox.operation_lease().is_some() || !workspace.work_is_settled() {
            return D::ParentNotReady;
        }
        if agent.validate_prerequisites(worktree).is_err()
            || !self.valid_recovery_worktree()
            || workspace.validate_prerequisites(sandbox).is_err()
            || workspace.resolved_commit.as_ref() != Some(&worktree.base_commit)
        {
            return D::InvalidState;
        }
        if agent.conversation.conversation_id.is_none()
            || agent.conversation.runtime_generation.is_none()
            || sandbox.runtime.as_ref().is_none_or(|runtime| {
                runtime.runtime_id.trim().is_empty()
                    || runtime.runtime_version.trim().is_empty()
                    || runtime
                        .boot_id
                        .as_ref()
                        .is_none_or(|id| id.trim().is_empty())
                    // Provider allocation and native conversation generations
                    // are independent counters; pin both, never equate them.
                    || runtime.provision_generation.is_none_or(|generation| generation == 0)
            })
        {
            return D::NativeIdentityRequired;
        }
        if sandbox.lifecycle.home.as_ref().is_none_or(|home| {
            home.validate(&sandbox.id).is_err()
                || home
                    .native_pool
                    .as_ref()
                    .is_some_and(|native| native.cleaned || native.cleanup.is_some())
                || home
                    .attachment()
                    .is_none_or(|attachment| attachment.identity().is_err())
        }) {
            return D::HomeIdentityRequired;
        }
        if sandbox.validate().is_err() {
            return D::InvalidState;
        }
        if agent.work.original_open.as_ref().is_none_or(|receipt| {
            !agent
                .conversation
                .conversation_id
                .as_deref()
                .is_some_and(|conversation| receipt.matches(&agent.id, conversation))
                || seconds_from_rfc3339(&receipt.completed_at).is_none_or(|at| at > now)
        }) {
            return D::OpenReceiptRequired;
        }
        if !agent.work.cleanup_debt.is_empty() {
            return D::EffectReconciliationRequired;
        }
        if pending {
            D::ContinueOriginalWork
        } else {
            D::EvidenceRequired
        }
    }

    fn valid_recovery_worktree(&self) -> bool {
        let tree = self.worktree;
        if tree.validate_prerequisites(self.workspace).is_ok() {
            return true;
        }
        // Numbered startup materializes the branch with the exact Open effect.
        // Prove that suffix before checking the original admission constraints.
        let (Some(open), Some(conversation)) = (
            self.agent.work.original_open.as_ref(),
            self.agent.conversation.conversation_id.as_deref(),
        ) else {
            return false;
        };
        if !valid_sha256(&open.operation_id)
            || !open.matches(&self.agent.id, conversation)
            || tree.branch != format!("cma/{}-{}", tree.name, open.operation_id)
        {
            return false;
        }
        let mut original = tree.clone();
        original.branch = format!("cma/{}", original.name);
        original.validate_prerequisites(self.workspace).is_ok()
    }

    fn same_lineage(&self) -> bool {
        let Self {
            agent,
            sandbox,
            workspace,
            worktree,
        } = self;
        agent.sandbox_id == sandbox.id
            && agent.owner == sandbox.owner
            && agent.workspace_id == workspace.id
            && workspace.sandbox_id == sandbox.id
            && workspace.owner == agent.owner
            && agent.worktree_id == worktree.id
            && worktree.workspace_id == workspace.id
            && worktree.sandbox_id == sandbox.id
            && worktree.owner == agent.owner
            && worktree.agent_id.as_ref() == Some(&agent.id)
    }
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn home_identity(sandbox: &Sandbox) -> Option<String> {
    sandbox
        .lifecycle
        .home
        .as_ref()?
        .attachment()?
        .identity()
        .ok()
}

#[cfg(test)]
mod tests;
