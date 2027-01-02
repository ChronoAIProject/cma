//! Decide when an unfinished Restart is rolled back, which Stop ends it and what its Agent keeps.
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

use crate::{
    agent_control_attempt::rules::Completion, agent_control_lineage::rules::stored_text,
    agent_stop_evidence::rules::StopReply,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The time at which the row may still be reserved for a rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationGuard {
    /// The lease has not ended.
    LiveLease,
    /// The time left before the deadline is needed for the rollback.
    PastCutoff,
}

/// How a rollback is reserved, and whether the reservation makes the lease longer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReservationPlan {
    pub guard: ReservationGuard,
    pub extends: bool,
}

/// The Restart that is rolled back and the effect that its Stop was sent under.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RolledBack<'a> {
    pub operation: &'a str,
    pub effect: &'a str,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub conversation: Option<&'a str>,
    pub origin: u64,
    pub fence: u64,
    /// The fence of the Restart and the fence of the reply, as the row stores them.
    pub stored_fence: i64,
    pub stored_authority: i64,
}

/// The reservation of the row. A missing or unreadable value is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredReservation<'a> {
    pub operation: Option<&'a str>,
    pub effect: Option<&'a str>,
    pub fence: Option<i64>,
    pub authority: Option<i64>,
}

/// What the accepted Restart came from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartedFrom<'a> {
    pub operation: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
    pub worktree_revision: u64,
    pub conversation: &'a str,
}

/// What the caller of a rollback gets, or what it has to read first.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RollbackEnd<W> {
    Answer(TransitionOutcome),
    ReadBack(W),
}

// Rule — An executing Restart is rolled back with a named cause: at its deadline only after the cutoff, after a refused effect while its lease lives. A started rollback is reserved again without a cause and without a longer lease.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures restart_rollback_plan_rule(operation, phase, cause, plan)))]
pub fn reservation_plan(
    operation: MajorOpKind,
    phase: OpExecPhase,
    cause: Option<RollbackCause>,
) -> Option<ReservationPlan> {
    if !matches!(operation, MajorOpKind::RestartAgent) {
        return None;
    }
    let (guard, extends) = match (phase, cause) {
        (OpExecPhase::Executing, Some(RollbackCause::Deadline)) => {
            (ReservationGuard::PastCutoff, true)
        }
        (OpExecPhase::Executing, Some(RollbackCause::EffectRefused)) => {
            (ReservationGuard::LiveLease, true)
        }
        (OpExecPhase::FencingRollback, None) => (ReservationGuard::LiveLease, false),
        _ => return None,
    };
    Some(ReservationPlan { guard, extends })
}

// Rule — The Stop of a rollback has the fence directly above the one of its Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures restart_rollback_fence_rule(fence, authority)))]
pub fn stop_authority(fence: u64) -> Option<u64> {
    fence.checked_add(1)
}

// Rule — A reservation holds the Agent for one lease from now, and never for less than before.
#[cfg_attr(verus_keep_ghost, verus_spec(until => ensures restart_rollback_until_rule(now_ms, lease_ms, held_ms, until)))]
pub fn reserved_until(now_ms: i64, lease_ms: i64, held_ms: i64) -> i64 {
    let until = match now_ms.checked_add(lease_ms) {
        Some(until) => until,
        None if lease_ms < 0 => i64::MIN,
        None => i64::MAX,
    };
    if until > held_ms {
        until
    } else {
        held_ms
    }
}

// Rule — The holder gets its lease back only from a reservation that was written.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures restart_rollback_lease_rule(outcome, lease, held)))]
pub fn reserved_lease<L>(outcome: TransitionOutcome, lease: L) -> Option<L> {
    match outcome {
        TransitionOutcome::Applied => Some(lease),
        TransitionOutcome::StaleFence | TransitionOutcome::Superseded => None,
    }
}

// Rule — Only the reply to a Stop, with a readable time, ends the reserved rollback of a Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures restart_rollback_reply_rule(operation, phase, completed_at, reply, admitted)))]
pub fn rollback_reply<R>(
    operation: MajorOpKind,
    phase: OpExecPhase,
    completed_at: Option<u64>,
    reply: Option<R>,
) -> Option<R> {
    if matches!(operation, MajorOpKind::RestartAgent)
        && matches!(phase, OpExecPhase::FencingRollback)
        && completed_at.is_some()
    {
        reply
    } else {
        None
    }
}

// Rule — A Restart is rolled back only by the Stop that it reserved: the reservation and the reply name this operation, this effect and a higher fence, no process is left, and the runtime, the Worktree and the conversation are the ones that the Restart came from.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped =>
    requires runtime.requires(()), crate::rules::answers_once(runtime),
    ensures restart_rollback_stop_rule(rollback, reserved, source, reply, worktree_revision, runtime, stopped),
))]
pub fn rollback_stopped<F: FnOnce() -> bool>(
    rollback: &RolledBack<'_>,
    reserved: &StoredReservation<'_>,
    source: &RestartedFrom<'_>,
    reply: &StopReply<'_>,
    worktree_revision: u64,
    runtime: F,
) -> bool {
    let effect = &reply.effect;
    let reservation = source.operation == rollback.operation
        && stored_text(reserved.operation, rollback.operation)
        && stored_text(reserved.effect, rollback.effect)
        && reserved.fence == Some(rollback.stored_fence)
        && reserved.authority == Some(rollback.stored_authority);
    let stop = effect.authority_fence > rollback.fence
        && effect.live_processes == 0
        && effect.slot == rollback.agent
        && effect.effect == rollback.effect
        && effect.origin_fence == rollback.origin
        && stored_text(effect.workspace, rollback.workspace);
    let same_runtime = effect.sandbox == source.sandbox
        && reply.generation == source.generation
        && reply.boot == source.boot
        && reply.home == source.home;
    reservation
        && stop
        && same_runtime
        && worktree_revision == source.worktree_revision
        && stored_text(rollback.conversation, source.conversation)
        && runtime()
}

// Rule — A committed write is applied, and an unknown one is read back. Every other end keeps its own answer.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures restart_rollback_end_rule(completion, end)))]
pub fn rollback_end<W, E, P>(completion: Completion<TransitionOutcome, W, E, P>) -> RollbackEnd<W> {
    match completion {
        Completion::Unchanged(outcome) => RollbackEnd::Answer(outcome),
        Completion::Committed(_) => RollbackEnd::Answer(TransitionOutcome::Applied),
        Completion::Unknown { write, .. } => RollbackEnd::ReadBack(write),
    }
}

// Rule — A Delete keeps the Stop before a Restart only when it takes the Agent out of that Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures closed_stop_kept_rule(current, next, kept)))]
pub fn keeps_closed_stop(current: AgentStatus, next: AgentStatus) -> bool {
    matches!(current, AgentStatus::Restarting) && matches!(next, AgentStatus::Deleting)
}

// Rule — The kept time is the stored one, and only when the Stop of the Restart ended at that time.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures closed_stop_time_rule(stored, completed, kept)))]
pub fn closed_stop_time<'a>(stored: &'a str, completed: &str) -> Option<&'a str> {
    if stored == completed {
        Some(stored)
    } else {
        None
    }
}

/// The time conditions of a guard. The server compares both with its own clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardTerms {
    /// An ended lease still counts when it lasted until the deadline.
    pub until_deadline: bool,
    /// The rollback may begin only so long before the deadline. Without a value it may begin at any time.
    pub headroom_ms: Option<i64>,
}

// Rule — A refused effect needs a live lease. A Restart at its deadline needs a live lease or one that lasted until the deadline, and only the time that its rollback takes may be left.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures rollback_guard_rule(guard, headroom_ms, terms)))]
pub fn guard_terms(guard: ReservationGuard, headroom_ms: i64) -> GuardTerms {
    match guard {
        ReservationGuard::LiveLease => GuardTerms {
            until_deadline: false,
            headroom_ms: None,
        },
        ReservationGuard::PastCutoff => GuardTerms {
            until_deadline: true,
            headroom_ms: Some(headroom_ms),
        },
    }
}
