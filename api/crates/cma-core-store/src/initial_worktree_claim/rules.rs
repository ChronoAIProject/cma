//! Evidence required before persisting the first AddWorktree claim.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::AgentStatus;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialLease {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub fence: u64,
    pub origin: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_claim_lease_rule(status, lease, operation_fence, result)))]
pub fn initial_claim_lease_matches(
    status: AgentStatus,
    lease: Option<InitialLease>,
    operation_fence: u64,
) -> bool {
    matches!(status, AgentStatus::Starting)
        && operation_fence == 1
        && matches!(
            lease,
            Some(InitialLease {
                kind: MajorOpKind::StartAgent,
                phase: OpExecPhase::Executing,
                fence: 1,
                origin: 1
            })
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitialWork {
    pub attempts: u32,
    pub cleanup_not_before: bool,
    pub cleanup_debt: usize,
    pub receipts: usize,
    pub original_open: bool,
    pub resolved_skills: bool,
    pub warm_conversation: bool,
    pub live_skills: usize,
    pub pre_restart_command: bool,
    pub worktree_recoveries: usize,
    pub requested_stop: bool,
    pub failed: bool,
    pub ready: bool,
    pub conversation: bool,
    pub runtime_generation: bool,
    pub conversation_operation: bool,
    pub active_turn: bool,
    pub turn_timeout: bool,
    pub queued_messages: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_claim_state_rule(&work, result)))]
pub fn initial_claim_work_is_empty(work: InitialWork) -> bool {
    work.attempts == 0
        && !work.cleanup_not_before
        && work.cleanup_debt == 0
        && work.receipts == 0
        && !work.original_open
        && !work.resolved_skills
        && !work.warm_conversation
        && work.live_skills == 0
        && !work.pre_restart_command
        && work.worktree_recoveries == 0
        && !work.requested_stop
        && !work.failed
        && !work.ready
        && !work.conversation
        && !work.runtime_generation
        && !work.conversation_operation
        && !work.active_turn
        && !work.turn_timeout
        && work.queued_messages == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_claim_history_rule(next_fence, explicit_null, receipts, cleanup_debt, result)))]
pub fn initial_claim_history_matches(
    next_fence: Option<i64>,
    explicit_null: bool,
    receipts: Option<usize>,
    cleanup_debt: Option<usize>,
) -> bool {
    next_fence == Some(1) && explicit_null && receipts == Some(0) && cleanup_debt == Some(0)
}

/// The current claim is unused only with its original lease and an empty journal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_claim_unused_rule(status, lease, operation_fence, &work, result)))]
pub fn initial_claim_unused(
    status: AgentStatus,
    lease: Option<InitialLease>,
    operation_fence: u64,
    work: InitialWork,
) -> bool {
    initial_claim_lease_matches(status, lease, operation_fence) && initial_claim_work_is_empty(work)
}

/// The revision is recorded only when a previous row exists, the current claim is unused and that row confirms it, asked in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires unused.requires(()), forall |row: P| #[trigger] retained.requires((row,)),
    ensures initial_claim_qualifies_rule(previous, unused, retained, result)
))]
pub fn initial_claim_qualifies<P, U: FnOnce() -> bool, R: FnOnce(P) -> bool>(
    previous: Option<P>,
    unused: U,
    retained: R,
) -> bool {
    match previous {
        Some(row) => unused() && retained(row),
        None => false,
    }
}
