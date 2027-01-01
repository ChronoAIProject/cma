//! Decide what proves that an Agent has stopped before its owner restarts it.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_restart_predecessor::rules::{same_evidence, StopEvidence},
    sandbox_transactions::stop_settlement::{
        stop_effect_matches, stop_runtime_evidence_complete, StopAuthority, StopEffect,
    },
};

/// The Agent whose Stop has to be proved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoppedAgent<'a> {
    pub agent: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub status: AgentStatus,
    pub reason: Option<&'a str>,
    pub requested: Option<&'a str>,
    pub stopped_at: Option<&'a str>,
    pub revision: u64,
    pub conversation: Option<&'a str>,
    pub trimmed: Option<&'a str>,
    /// The operation that still holds the Agent, and its fence.
    pub operation: Option<&'a str>,
    pub fence: u64,
}

/// What the runtime answered to a Stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopReply<'a> {
    pub effect: StopEffect<'a>,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// The end of a Stop as its text and in seconds. An unreadable time has no seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopTime<'a> {
    pub text: &'a str,
    pub seconds: Option<u64>,
}

/// The stored acknowledgement of an owner Stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredStop<'a> {
    pub evidence: StopEvidence<'a>,
    pub worktree: &'a str,
    pub conversation: &'a str,
}

/// The reservation under which an unfinished Restart was stopped again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackReservation<'a> {
    pub operation: &'a str,
    pub origin: u64,
    pub write: u64,
    pub authority: u64,
    pub effect: &'a str,
}

/// The settled operation of the row and the revision at which it settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SettledRestart<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub revision: u64,
}

/// The conversation that the stopped Restart left, as stored and trimmed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct KeptConversation<'a> {
    pub text: &'a str,
    pub trimmed: &'a str,
}

// Rule — A reply proves a Stop only for the exact slot under the present fence, with a named runtime and a readable end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reply_evidence_rule(agent, lease, effect, reply, completed, result)))]
pub fn reply_evidence<'a>(
    agent: &StoppedAgent<'a>,
    lease: &LeaseObservation<'a>,
    effect: &'a str,
    reply: &Option<StopReply<'a>>,
    completed: StopTime<'a>,
) -> Option<StopEvidence<'a>> {
    let Some(reply) = reply else {
        return None;
    };
    let authority = StopAuthority {
        sandbox: agent.sandbox,
        workspace: agent.workspace,
        origin_fence: lease.origin,
        write_fence: lease.fence,
        effect,
        agent: agent.agent,
    };
    if stop_effect_matches(authority, reply.effect)
        && stop_runtime_evidence_complete(reply.generation, reply.boot, reply.home)
        && completed.seconds.is_some()
    {
        Some(StopEvidence {
            agent: agent.agent,
            workspace: agent.workspace,
            sandbox: agent.sandbox,
            generation: reply.generation,
            home: reply.home,
            boot: reply.boot,
            operation: lease.id,
            fence: lease.origin,
            completed: completed.text,
            completed_at: completed.seconds,
        })
    } else {
        None
    }
}

// Rule — An owner Stop is proved only while its own Stop operation is executing and the Agent has a conversation to keep.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_stop_rule(agent, lease, effect, reply, completed, result)))]
pub fn owner_stop<'a>(
    agent: &StoppedAgent<'a>,
    lease: &LeaseObservation<'a>,
    effect: &'a str,
    reply: &Option<StopReply<'a>>,
    completed: StopTime<'a>,
) -> Option<StopEvidence<'a>> {
    let named = match agent.trimmed {
        Some(conversation) => !conversation.is_empty(),
        None => false,
    };
    if named
        && matches!(lease.kind, MajorOpKind::StopAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
    {
        reply_evidence(agent, lease, effect, reply, completed)
    } else {
        None
    }
}

// Rule — A stored acknowledgement counts only for an owner Stop that its own reply proves again with the same values, and at the time at which the Agent stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_acknowledged_rule(agent, stored, proved, result)))]
pub fn stop_acknowledged(
    agent: &StoppedAgent<'_>,
    stored: &StoredStop<'_>,
    proved: &Option<StopEvidence<'_>>,
) -> bool {
    let reason = match agent.requested {
        Some(requested) => Some(requested),
        None => agent.reason,
    };
    let timed = if matches!(agent.status, AgentStatus::Stopped) {
        stored_text(agent.stopped_at, stored.evidence.completed)
    } else {
        true
    };
    match proved {
        Some(proved) => {
            timed
                && stored_text(reason, "owner")
                && same_evidence(proved, &stored.evidence)
                && stored.worktree == agent.worktree
                && stored_text(agent.conversation, stored.conversation)
        }
        None => false,
    }
}

// Rule — The Stop after an unfinished Restart is reserved by that Restart, one fence above its last write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_reserved_rule(reservation, lease, effect, result)))]
pub fn rollback_reserved(
    reservation: &RollbackReservation<'_>,
    lease: &LeaseObservation<'_>,
    effect: &str,
) -> bool {
    matches!(lease.kind, MajorOpKind::RestartAgent)
        && matches!(lease.phase, OpExecPhase::FencingRollback)
        && !lease.id.is_empty()
        && lease.origin > 0
        && reservation.operation == lease.id
        && reservation.origin == lease.origin
        && reservation.write >= reservation.origin
        && reservation.write < reservation.authority
        && reservation.authority - reservation.write == 1
        && reservation.authority == lease.fence
        && reservation.effect == effect
}

// Rule — An Agent rests after an owner Stop only when it stopped at this time, keeps this conversation, and no request or operation holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_rest_rule(agent, conversation, completed, result)))]
pub fn owner_rest(
    agent: &StoppedAgent<'_>,
    conversation: &KeptConversation<'_>,
    completed: StopTime<'_>,
) -> bool {
    matches!(agent.status, AgentStatus::Stopped)
        && stored_text(agent.reason, "owner")
        && agent.requested.is_none()
        && agent.operation.is_none()
        && stored_text(agent.stopped_at, completed.text)
        && !conversation.trimmed.is_empty()
        && stored_text(agent.conversation, conversation.text)
}

// Rule — A stopped Restart proves its Stop only for a resting Agent, under its own reservation, when it is the settled operation of the row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_stop_rule(agent, lease, effect, reservation, settled, conversation, reply, completed, result)))]
#[allow(clippy::too_many_arguments)]
pub fn rollback_stop<'a>(
    agent: &StoppedAgent<'a>,
    lease: &LeaseObservation<'a>,
    effect: &'a str,
    reservation: &RollbackReservation<'_>,
    settled: &SettledRestart<'_>,
    conversation: &KeptConversation<'_>,
    reply: &Option<StopReply<'a>>,
    completed: StopTime<'a>,
) -> Option<StopEvidence<'a>> {
    if owner_rest(agent, conversation, completed)
        && agent.fence == lease.fence
        && rollback_reserved(reservation, lease, effect)
        && settled.operation == lease.id
        && settled.fence == lease.fence
        && settled.revision > 0
        && settled.revision <= agent.revision
    {
        reply_evidence(agent, lease, effect, reply, completed)
    } else {
        None
    }
}

// Rule — A stored acknowledgement is always the one that is read; only without it the stopped Restart counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall|value: V| acknowledged.requires((value,)),
        rolled_back.requires(()),
        stored matches Some(value) ==> forall |one: R, two: R| #[trigger] acknowledged.ensures((value,), one) && #[trigger] acknowledged.ensures((value,), two) ==> one == two,
        forall |one: R, two: R| #[trigger] rolled_back.ensures((), one) && #[trigger] rolled_back.ensures((), two) ==> one == two,
    ensures stop_source_rule(stored, acknowledged, rolled_back, result),
))]
pub fn stop_source<V, R, A: FnOnce(V) -> R, B: FnOnce() -> R>(
    stored: Option<V>,
    acknowledged: A,
    rolled_back: B,
) -> R {
    match stored {
        Some(value) => acknowledged(value),
        None => rolled_back(),
    }
}

// Rule — A value that has to be there is returned unchanged, and without it the named error is.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_value_rule(stored, missing, result)))]
pub fn required_value<V, E>(stored: Option<V>, missing: E) -> Result<V, E> {
    match stored {
        Some(value) => Ok(value),
        None => Err(missing),
    }
}
