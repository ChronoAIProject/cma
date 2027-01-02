//! Explicit recovery of a never-started Agent without touching indeterminate Git data.
use cma_operation_runner::{
    agent_worktree_recovery::{
        RecoveryAgent, RecoveryLink, RecoveryOriginal, recovery_counters_valid, recovery_distinct,
        recovery_edges_valid, recovery_indeterminate_failure, recovery_numbered_failure,
        recovery_operation_valid, recovery_original_valid, recovery_prefix_valid,
        recovery_receipt_operation_matches, recovery_workspace, validate_recovery_archive,
    },
    fenced_timeout::remove_workspace_offline::removal_worktree_ordinal,
};
use layer3_adapter::WorktreeRequest;
use serde::{Deserialize, Serialize};

use super::lifecycle::{ActiveOpLease, MajorOpKind};
use super::store::AgentControlStoreError;
use super::{
    Agent, AgentCleanupDebt, AgentOrigin, AgentStatus, FirstMessageDelivery, Sandbox,
    SandboxModelError, SandboxStatus, TypedFailure, Workspace, WorkspaceStatus, Worktree,
    WorktreeStatus,
};
use crate::{Caller, Capability, SubjectId, WorktreeId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorktreeRecovery {
    pub operation_id: String,
    pub requested_by: SubjectId,
    pub admitted_at: String,
    pub original_worktree: Worktree,
    pub original_failure: TypedFailure,
    pub original_cleanup_debt: WorktreeAddFailureEvidence,
    pub original_agent_revision: u64,
    pub original_log_sequence: u64,
    pub original_next_fence: u64,
    pub successor_worktree_id: WorktreeId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorktreeAddFailureEvidence {
    #[serde(rename = "step")]
    action: WorktreeAddAction,
    pub operation_id: String,
    pub request_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum WorktreeAddAction {
    #[serde(rename = "add_worktree")]
    Add,
}

impl WorktreeAddFailureEvidence {
    fn from_debt(debt: &AgentCleanupDebt) -> Option<Self> {
        let worktree =
            AgentCleanupDebt::worktree(debt.operation_id.clone(), debt.request_sha256.clone());
        (debt == &worktree).then_some(Self {
            action: WorktreeAddAction::Add,
            operation_id: debt.operation_id.clone(),
            request_sha256: debt.request_sha256.clone(),
        })
    }

    // formal: blocked — Check the original add-operation ID before computing the recorded Worktree receipt. | cross-crate call | Runner matches the full original operation and Wire checks the exact three-field digest. | sandbox::agent_worktree_recovery::tests::recorded_checkout_receipt_preserves_original_frame
    fn matches(&self, worktree: &Worktree, workspace_name: &str) -> bool {
        if !recovery_receipt_operation_matches(&self.operation_id, workspace_name, &worktree.name) {
            return false;
        }
        WorktreeRequest {
            operation_id: self.operation_id.clone(),
            request_sha256: self.request_sha256.clone(),
            workspace: workspace_name.to_owned(),
            name: worktree.name.clone(),
            base: worktree.base_commit.clone(),
        }
        .has_valid_sha256()
    }

    // formal: blocked — Bind the exact workspace slice in the recorded path to the retained receipt. | cross-crate call | Runner recovery_workspace selects the nonempty byte range and the Wire request checks its digest. | sandbox::agent_worktree_recovery::tests::recorded_checkout_receipt_preserves_original_frame
    fn matches_recorded_worktree(&self, worktree: &Worktree) -> bool {
        recovery_workspace(
            worktree.path.as_bytes(),
            super::workspace::SANDBOX_HOME.as_bytes(),
            worktree.name.as_bytes(),
        )
        .and_then(|(start, end)| worktree.path.get(start..end))
        .is_some_and(|name| self.matches(worktree, name))
    }
}

pub struct AgentWorktreeRecoveryContext<'a> {
    pub agent: &'a Agent,
    pub worktree: &'a Worktree,
    pub workspace: &'a Workspace,
    pub sandbox: &'a Sandbox,
    pub caller: &'a Caller,
    pub live_agents: u8,
}

#[derive(Debug, Clone)]
pub struct AgentWorktreeRecoveryMutation {
    pub agent: Agent,
    pub retained_worktree: Worktree,
    pub successor_worktree: Worktree,
    pub workspace: Workspace,
}

fn recovery_startup_id(agent: &Agent, requester: &SubjectId, operation_id: &str) -> String {
    crate::DeterministicKeyTree::ingress_scope_key(
        requester.as_str(),
        "recover_agent_worktree",
        &format!("{}:{operation_id}", agent.id),
    )
}

// formal: blocked — Preserve the exact recovery operation grammar. | cross-crate call | Runner recovery_operation_valid checks the actual original bytes. | sandbox::agent_worktree_recovery::tests::recovery_operation_and_failure_preserve_recorded_spellings
fn valid_operation(value: &str) -> bool {
    recovery_operation_valid(value.as_bytes())
}

// formal: blocked — Preserve the two existing indeterminate runtime checkout refusals. | cross-crate call | Runner checks the original failure class and detail prefix. | sandbox::agent_worktree_recovery::tests::recovery_operation_and_failure_preserve_recorded_spellings
fn is_indeterminate_checkout(failure: &TypedFailure) -> bool {
    recovery_indeterminate_failure(&failure.class, failure.detail.as_bytes())
}

// formal: blocked — Preserve only the numbered retained checkout refusal. | cross-crate call | Runner recovery_numbered_failure checks the original class and exact numbered detail. | sandbox::agent_worktree_recovery::tests::recovery_operation_and_failure_preserve_recorded_spellings
fn is_numbered_checkout_failure(failure: &TypedFailure) -> bool {
    recovery_numbered_failure(&failure.class, failure.detail.as_bytes())
}

/// Fingerprint the disputed checkout using the Worktree recovery receipt format.
pub fn worktree_add_cleanup_debt(workspace: &Workspace, worktree: &Worktree) -> AgentCleanupDebt {
    AgentCleanupDebt::worktree(
        format!("worktree:{}:{}:add:v1", workspace.name, worktree.name),
        worktree_add_digest(&workspace.name, worktree),
    )
}

// formal: blocked — Fingerprint the original workspace name, Worktree name and base using the retained add frame. | cross-crate call | Wire encode_add_worktree fixes the tag, UTF-8 byte lengths and field order; the operation ID is outside that frame. | sandbox::agent_worktree_recovery::tests::recorded_checkout_receipt_preserves_original_frame
fn worktree_add_digest(workspace_name: &str, worktree: &Worktree) -> String {
    WorktreeRequest::new(
        "",
        workspace_name,
        worktree.name.as_str(),
        worktree.base_commit.as_str(),
    )
    .request_sha256
}

pub(super) fn exact_recorded_worktree_debt(debt: &AgentCleanupDebt, worktree: &Worktree) -> bool {
    WorktreeAddFailureEvidence::from_debt(debt)
        .is_some_and(|evidence| evidence.matches_recorded_worktree(worktree))
}

impl Agent {
    /// Creation provenance and the initial log forever describe the original worktree.
    pub fn creation_worktree_id(&self) -> &WorktreeId {
        self.work
            .worktree_recoveries
            .first()
            .map_or(&self.worktree_id, |attempt| &attempt.original_worktree.id)
    }

    /// Match the numbered startup admitted for the most recent replacement Worktree.
    pub fn is_worktree_recovery_startup(&self, lease: &ActiveOpLease) -> bool {
        lease.op_kind == MajorOpKind::StartAgent
            && self.matches_worktree_recovery_startup(&lease.op_id, lease.originating_fence())
    }

    /// Match the latest replacement after the startup lease has settled.
    pub fn matches_worktree_recovery_startup(&self, operation: &str, fence: u64) -> bool {
        self.work.worktree_recoveries.last().is_some_and(|attempt| {
            self.worktree_id == attempt.successor_worktree_id
                && fence > attempt.original_next_fence
                && operation
                    == recovery_startup_id(self, &attempt.requested_by, &attempt.operation_id)
        })
    }

    // formal: blocked — Validate every actual retained attempt in stored order, including prior links and the final Agent Worktree. | cross-crate call | Runner validate_recovery_archive owns the bound and traversal; the callback uses the actual record and checked identity, counters, ordinal, receipt, prefix and edges. | sandbox::store::memory::agent_worktree_recovery_tests::recovery_chain_retains_all_failures_and_old_replay_never_allocates_again
    pub fn validate_worktree_recoveries(&self) -> Result<(), SandboxModelError> {
        let attempts = &self.work.worktree_recoveries;
        let agent = RecoveryAgent {
            id: self.id.as_str(),
            workspace: self.workspace_id.as_str(),
            sandbox: self.sandbox_id.as_str(),
            owner: self.owner.as_str(),
            revision: self.revision,
            log_sequence: self.conversation.last_seq,
            next_fence: self.work.next_fence,
        };
        validate_recovery_archive(attempts, |index, attempt| {
            let original = &attempt.original_worktree;
            let current = recovery_link(attempt);
            valid_operation(&attempt.operation_id)
                && recovery_original_valid(
                    agent,
                    RecoveryOriginal {
                        workspace: original.workspace_id.as_str(),
                        sandbox: original.sandbox_id.as_str(),
                        owner: original.owner.as_str(),
                        agent: original.agent_id.as_ref().map(|id| id.as_str()),
                        status: original.status,
                        revision: original.revision,
                        branch: &original.branch,
                        name: &original.name,
                        base: &original.base_commit,
                    },
                    crate::seconds_from_rfc3339(&attempt.admitted_at),
                    attempt.requested_by.as_str(),
                )
                && removal_worktree_ordinal(&original.name).is_some()
                && is_indeterminate_checkout(&attempt.original_failure)
                && attempt
                    .original_cleanup_debt
                    .matches_recorded_worktree(original)
                && recovery_counters_valid(
                    agent,
                    attempt.original_agent_revision,
                    attempt.original_log_sequence,
                    attempt.original_next_fence,
                    current,
                )
                && recovery_prefix_valid(&attempts[..index], |previous| {
                    recovery_distinct(recovery_link(previous), current)
                })
                && recovery_edges_valid(
                    index,
                    attempts.len(),
                    current,
                    index
                        .checked_sub(1)
                        .map(|prior| attempts[prior].successor_worktree_id.as_str()),
                    self.worktree_id.as_str(),
                )
        })
    }
}

// formal: no decision — Borrow the exact operation, original and successor IDs.
fn recovery_link(attempt: &AgentWorktreeRecovery) -> RecoveryLink<'_> {
    RecoveryLink {
        operation: &attempt.operation_id,
        original: attempt.original_worktree.id.as_str(),
        successor: attempt.successor_worktree_id.as_str(),
    }
}

/// Run only inside the store's transaction/lock. `None` is a durable idempotent
/// replay, including after a later delete; it must never resurrect that Agent.
pub fn plan_agent_worktree_recovery(
    context: AgentWorktreeRecoveryContext<'_>,
    operation_id: &str,
    successor_id: &WorktreeId,
    now: String,
) -> Result<Option<AgentWorktreeRecoveryMutation>, AgentControlStoreError> {
    use AgentControlStoreError as Error;
    let AgentWorktreeRecoveryContext {
        agent,
        worktree,
        workspace,
        sandbox,
        caller,
        live_agents,
    } = context;
    let admin = caller.authorization.allows(Capability::ControlAnySandbox);
    if !admin
        && (!caller.authorization.allows(Capability::UseOwnSandboxes)
            || caller.subject != agent.owner)
    {
        return Err(Error::NotFound);
    }
    agent
        .validate_worktree_recoveries()
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    if !valid_operation(operation_id) || crate::seconds_from_rfc3339(&now).is_none() {
        return Err(Error::WorktreeRecoveryConflict);
    }
    if let Some(attempt) = agent
        .work
        .worktree_recoveries
        .iter()
        .find(|a| a.operation_id == operation_id)
    {
        return if attempt.requested_by == caller.subject {
            Ok(None)
        } else {
            Err(Error::WorktreeRecoveryConflict)
        };
    }
    let no_started_effects = agent.ready_at.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.operation.is_none()
        && agent.conversation.queued_messages.is_empty()
        && agent.conversation.observations.is_empty()
        && agent.work.receipts.is_empty()
        && (agent.work.resolved_skills.is_none()
            || (agent.operation_fence() > 0
                && agent
                    .failure
                    .as_ref()
                    .is_some_and(is_numbered_checkout_failure)))
        && agent.work.warm_conversation_id.is_none()
        && agent.work.live_skills.is_empty()
        && agent
            .conversation
            .first_message
            .as_ref()
            .is_none_or(|message| {
                message.state == FirstMessageDelivery::Queued
                    && message.attempt == 0
                    && message.recovery_generation == 0
                    && message.fence_sequence == 0
                    && message.dispatch_generation == 0
                    && message.turn_sequence.is_none()
                    && message.dispatch_fenced_at.is_none()
                    && message.write_confirmed_at.is_none()
                    && message.execution_observed_at.is_none()
                    && message.completed_at.is_none()
                    && message.failed_at.is_none()
                    && message.failure.is_none()
                    && message.validate().is_ok()
            });
    if !no_started_effects
        || agent.status != AgentStatus::Failed
        || !matches!(
            agent.origin,
            AgentOrigin::Manual | AgentOrigin::WorkspaceProfile { .. }
        )
        || agent.operation_lease().is_some()
        || agent.work.lease.is_some()
        || agent.work.cleanup_not_before.is_some()
        || agent.requested_stop_reason.is_some()
        || agent.stop_reason.is_some()
        || agent.stopped_at.is_some()
        || agent.deleted_at.is_some()
        || agent.work.worktree_recoveries.len() >= 64
        || agent.work.cleanup_debt.len() != 1
        || agent
            .failure
            .as_ref()
            .is_none_or(|failure| !is_indeterminate_checkout(failure))
        || agent.id
            != *worktree
                .agent_id
                .as_ref()
                .ok_or(Error::WorktreeRecoveryConflict)?
        || agent.worktree_id != worktree.id
        || agent.workspace_id != workspace.id
        || agent.sandbox_id != sandbox.id
        || agent.owner != sandbox.owner
        || worktree.status != WorktreeStatus::Failed
        || workspace.status != WorkspaceStatus::Ready
        || workspace.resolved_commit.is_none()
        || !workspace.work_is_settled()
        || workspace.removed_at.is_some()
        || workspace.owner != agent.owner
        || workspace.sandbox_id != sandbox.id
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.in_flight_operation().is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || sandbox.lifecycle.runtime_provision.is_some()
        || sandbox.lifecycle.home_recovery.is_some()
        || sandbox.lifecycle.unpublished_recovery.is_some()
        || sandbox.lifecycle.failed_provision.is_some()
        || sandbox.work.lease.is_some()
    {
        return Err(Error::WorktreeRecoveryConflict);
    }
    worktree
        .validate_prerequisites(workspace)
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let debt = WorktreeAddFailureEvidence::from_debt(&agent.work.cleanup_debt[0])
        .filter(|evidence| evidence.matches(worktree, &workspace.name))
        .ok_or(Error::WorktreeRecoveryConflict)?;
    if successor_id == &worktree.id
        || agent
            .work
            .worktree_recoveries
            .iter()
            .any(|a| &a.original_worktree.id == successor_id)
        || workspace.next_worktree_number
            <= worktree.name[3..]
                .parse::<u64>()
                .map_err(|_| Error::WorktreeRecoveryConflict)?
    {
        return Err(Error::WorktreeRecoveryConflict);
    }
    if live_agents >= sandbox.limits.max_agents_per_workspace {
        return Err(Error::LimitReached {
            limit: sandbox.limits.max_agents_per_workspace,
            live: live_agents,
        });
    }
    let mut next_workspace = workspace.clone();
    let name = format!("wt-{}", workspace.next_worktree_number);
    next_workspace.next_worktree_number = workspace
        .next_worktree_number
        .checked_add(1)
        .ok_or(Error::Conflict)?;
    next_workspace.revision = workspace.revision.checked_add(1).ok_or(Error::Conflict)?;
    let successor = Worktree {
        id: successor_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: agent.owner.clone(),
        path: format!("{}/.worktrees/{name}", workspace.path),
        branch: format!("cma/{name}"),
        name,
        base_commit: worktree.base_commit.clone(),
        status: WorktreeStatus::Creating,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    successor
        .validate_prerequisites(workspace)
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let mut next = agent.clone();
    next.work.worktree_recoveries.push(AgentWorktreeRecovery {
        operation_id: operation_id.into(),
        requested_by: caller.subject.clone(),
        admitted_at: now.clone(),
        original_worktree: worktree.clone(),
        original_failure: agent.failure.clone().expect("validated failure"),
        original_cleanup_debt: debt,
        original_agent_revision: agent.revision,
        original_log_sequence: agent.conversation.last_seq,
        original_next_fence: agent.work.next_fence,
        successor_worktree_id: successor.id.clone(),
    });
    next.worktree_id = successor.id.clone();
    next.status = AgentStatus::Starting;
    next.failure = None;
    next.updated_at = now.clone();
    next.revision = agent.revision.checked_add(1).ok_or(Error::Conflict)?;
    next.work.next_fence = agent
        .work
        .next_fence
        .checked_add(1)
        .ok_or(Error::Conflict)?;
    next.work.cleanup_debt.clear(); // Exact original debt remains in the immutable archive above.
    let at_ms = crate::seconds_from_rfc3339(&now)
        .and_then(|seconds| seconds.checked_mul(1000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or(Error::WorktreeRecoveryConflict)?;
    let start_id = recovery_startup_id(agent, &caller.subject, operation_id);
    let mut startup = ActiveOpLease::successor(
        None,
        start_id,
        MajorOpKind::StartAgent,
        "unclaimed".into(),
        at_ms,
    )
    .ok_or(Error::Conflict)?;
    startup.op_fence = agent
        .operation_fence()
        .max(agent.work.next_fence)
        .checked_add(1)
        .ok_or(Error::Conflict)?;
    startup.lease_until_ms = at_ms;
    next.work.settle(now);
    next.hydrate_operation_lease(Some(startup));
    next.validate_worktree_recoveries()
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let mut retained_worktree = worktree.clone();
    retained_worktree.agent_id = None;
    retained_worktree.revision = worktree.revision.checked_add(1).ok_or(Error::Conflict)?;
    Ok(Some(AgentWorktreeRecoveryMutation {
        agent: next,
        retained_worktree,
        successor_worktree: successor,
        workspace: next_workspace,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentId, SandboxId, WorkspaceId};

    #[test]
    fn recovery_operation_and_failure_preserve_recorded_spellings() {
        assert!(valid_operation("A-z_09"));
        assert!(valid_operation(&"X".repeat(128)));
        for invalid in ["", "x y", "x/y", "x.y", "é", &"x".repeat(129)] {
            assert!(!valid_operation(invalid), "{invalid:?}");
        }

        for (class, detail, indeterminate, numbered) in [
            (
                "agent_runtime_rejected",
                "runtime_mutation_outcome_unknown: ",
                true,
                false,
            ),
            (
                "agent_runtime_rejected",
                "runtime_mutation_outcome_unknown: x",
                true,
                false,
            ),
            (
                "agent_runtime_rejected",
                "agent_worktree_checkout_retained: ",
                true,
                true,
            ),
            (
                "agent_runtime_rejected",
                "agent_worktree_checkout_retained: x",
                true,
                true,
            ),
            (
                "agent_runtime_rejected",
                "agent_worktree_checkout_retained:",
                false,
                false,
            ),
            (
                "agent_runtime_rejected",
                "runtime_mutation_outcome_unknown:",
                false,
                false,
            ),
            (
                "agent_runtime_rejected",
                "x agent_worktree_checkout_retained: x",
                false,
                false,
            ),
            ("other", "agent_worktree_checkout_retained: x", false, false),
            ("other", "runtime_mutation_outcome_unknown: x", false, false),
        ] {
            let failure = TypedFailure {
                class: class.into(),
                detail: detail.into(),
            };
            assert_eq!(
                is_indeterminate_checkout(&failure),
                indeterminate,
                "{failure:?}"
            );
            assert_eq!(
                is_numbered_checkout_failure(&failure),
                numbered,
                "{failure:?}"
            );
        }
    }

    #[test]
    fn recorded_checkout_receipt_preserves_original_frame() {
        let mut tree = Worktree {
            id: WorktreeId::generate(),
            workspace_id: WorkspaceId::generate(),
            sandbox_id: SandboxId::generate(),
            owner: SubjectId::new("owner"),
            name: "wt-+01".into(),
            path: "/home/cma/répo/.worktrees/wt-+01".into(),
            branch: "cma/wt-+01".into(),
            base_commit: "β".into(),
            status: WorktreeStatus::Failed,
            agent_id: Some(AgentId::generate()),
            revision: 1,
        };
        // SHA-256 of the original tag, 5 UTF-8 bytes of workspace, 6 bytes of
        // name and 2 UTF-8 bytes of base, each with its four-byte length.
        let digest = "78a91684a5de12149911218fe12d4fc840028f386bdd57cefffa9adc2db275ad";
        assert_eq!(worktree_add_digest("répo", &tree), digest);
        let mut receipt = WorktreeAddFailureEvidence {
            action: WorktreeAddAction::Add,
            operation_id: "worktree:répo:wt-+01:add:v1".into(),
            request_sha256: digest.into(),
        };
        assert!(receipt.matches(&tree, "répo"));
        assert!(receipt.matches_recorded_worktree(&tree));
        assert!(!receipt.matches(&tree, "repo"));
        let original = tree.clone();
        for path in [
            "home/cma/répo/.worktrees/wt-+01",
            "/home/cma//.worktrees/wt-+01",
            "/home/cma/répo/.worktrees/wt-1",
            "/home/cma/répo/.worktrees/wt-+01/",
        ] {
            tree.path = path.into();
            assert!(!receipt.matches_recorded_worktree(&tree), "{path:?}");
        }
        tree = original.clone();
        receipt.operation_id.push('x');
        assert!(!receipt.matches_recorded_worktree(&tree));
        receipt.operation_id.pop();
        receipt.request_sha256 = digest.to_uppercase();
        assert!(!receipt.matches_recorded_worktree(&tree));
        receipt.request_sha256 = digest.into();
        tree.base_commit.push('x');
        assert!(!receipt.matches_recorded_worktree(&tree));
        tree = original;
        assert!(receipt.matches_recorded_worktree(&tree));
    }
}
