//! Qualify the observed records used by claimed Agent controls.

use super::stop_settlement_rules::StopReason;
use cma_sandbox_domain::{
    first_message_shape::FirstMessageDelivery,
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_helper_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlAgentIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub status: AgentStatus,
}

// Rule — Require the claimed owner, hierarchy and Agent state for the executing kind.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures control_claim_matches_rule(expected, observed, kind, valid)))]
pub fn control_claim_matches(
    expected: ControlAgentIdentity<'_>,
    observed: ControlAgentIdentity<'_>,
    kind: MajorOpKind,
) -> bool {
    expected.owner == observed.owner
        && expected.sandbox == observed.sandbox
        && expected.workspace == observed.workspace
        && expected.worktree == observed.worktree
        && expected.status as u8 == observed.status as u8
        && matches!(
            (observed.status, kind),
            (AgentStatus::Stopping, MajorOpKind::StopAgent)
                | (AgentStatus::Restarting, MajorOpKind::RestartAgent)
        )
}

// Rule — A receiver slot must name this Agent and the exact executing authority.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures control_slot_matches_rule(agent, writer, phase, target, valid)))]
pub fn control_slot_matches(
    agent: &str,
    writer: u64,
    phase: OpExecPhase,
    target: Option<(&str, u64)>,
) -> bool {
    matches!(target, Some((slot, fence)) if slot == agent && fence == writer)
        && matches!(phase, OpExecPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlReceiver<'a> {
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub agent: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub generation: u64,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedControlReceiver<'a> {
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub assigned_agent: Option<&'a str>,
    pub runtime: Option<(&'a str, Option<&'a str>, Option<u64>)>,
    pub home: Option<Option<&'a str>>,
    pub workspace_status: WorkspaceStatus,
    pub sandbox_status: SandboxStatus,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlReceiverStep {
    ReadHome,
    Superseded,
    AwaitingQuiescence,
    Proceed,
}

// Rule — Match the original receiver before checking home and its permitted parent states.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures control_receiver_rule(expected, observed, step)))]
pub fn control_receiver(
    expected: &ControlReceiver<'_>,
    observed: &ObservedControlReceiver<'_>,
) -> ControlReceiverStep {
    if expected.workspace != observed.workspace
        || expected.worktree != observed.worktree
        || !matches!(observed.assigned_agent, Some(agent) if agent == expected.agent)
        || !matches!(observed.runtime, Some((runtime, Some(boot), Some(generation)))
            if runtime == expected.runtime && boot == expected.boot && generation == expected.generation)
    {
        return ControlReceiverStep::Superseded;
    }
    let Some(home) = observed.home else {
        return ControlReceiverStep::ReadHome;
    };
    if !matches!(home, Some(home) if home == expected.home)
        || !matches!(
            observed.workspace_status,
            WorkspaceStatus::Ready | WorkspaceStatus::Removing
        )
    {
        return ControlReceiverStep::Superseded;
    }
    if matches!(
        observed.sandbox_status,
        SandboxStatus::Active | SandboxStatus::Provisioning
    ) {
        ControlReceiverStep::Proceed
    } else {
        ControlReceiverStep::AwaitingQuiescence
    }
}

// Rule — Return the untracked lease or the exact compatible observation from the watch.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures confirmed_control_lease_rule(original, watched, held)))]
pub fn confirmed_control_lease<'a>(
    original: &'a ActiveOpLease,
    watched: Option<Option<&'a ActiveOpLease>>,
) -> Option<&'a ActiveOpLease> {
    match watched {
        None => Some(original),
        Some(Some(current)) if current.renews(original) => Some(current),
        Some(_) => None,
    }
}

// Rule — Require the persisted renewal against both lease observations before comparing the normalized Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires control_comparison((current, expected), normalized_equal),
    ensures renewed_control_agent_rule(persisted, held, earlier, current, expected, normalized_equal, valid)
))]
pub fn renewed_control_agent<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    persisted: Option<&ActiveOpLease>,
    held: &ActiveOpLease,
    earlier: Option<&ActiveOpLease>,
    current: &'a A,
    expected: &'a A,
    normalized_equal: F,
) -> bool {
    let Some(persisted) = persisted else {
        return false;
    };
    persisted.renews(held)
        && match earlier {
            Some(earlier) => persisted.renews(earlier),
            None => true,
        }
        && normalized_equal(current, expected)
}

// Rule — Accept scoped owner Stop settlement only for the idle Stopping Agent under authorized lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures owner_stop_entry_rule(kind, phase, status, active_turn, lineage_authorized, valid)))]
pub fn owner_stop_entry(
    kind: MajorOpKind,
    phase: OpExecPhase,
    status: AgentStatus,
    active_turn: Option<u64>,
    lineage_authorized: bool,
) -> bool {
    matches!(kind, MajorOpKind::StopAgent)
        && matches!(phase, OpExecPhase::Executing)
        && matches!(status, AgentStatus::Stopping)
        && active_turn.is_none()
        && lineage_authorized
}

// Rule — Stage an undispatched Stop only from the matching revision and exact executing lease.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires observed matches Some(stored) ==> control_comparison((stored, lease), equal),
    ensures undispatched_stop_entry_rule(qualified, status, revision, expected, observed, lease, equal, valid)
))]
pub fn undispatched_stop_entry<'a, F: FnOnce(&'a ActiveOpLease, &'a ActiveOpLease) -> bool>(
    qualified: bool,
    status: AgentStatus,
    revision: u64,
    expected: u64,
    observed: Option<&'a ActiveOpLease>,
    lease: &'a ActiveOpLease,
    equal: F,
) -> bool {
    qualified
        && matches!(status, AgentStatus::Stopping)
        && revision == expected
        && matches!(observed, Some(stored) if equal(stored, lease))
        && matches!(
            lease.observe(),
            LeaseObservation {
                kind: MajorOpKind::StopAgent,
                phase: OpExecPhase::Executing,
                ..
            }
        )
}

// Rule — Only the active turn of a Stopping Agent with an owner Stop lease may be interrupted.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures owner_turn_rule(status, owner, kind, active, turn)))]
pub fn owner_turn(
    status: AgentStatus,
    owner: Option<StopReason>,
    kind: Option<MajorOpKind>,
    active: Option<u64>,
) -> Option<u64> {
    if matches!(status, AgentStatus::Stopping)
        && matches!(owner, Some(StopReason::Owner))
        && matches!(kind, Some(MajorOpKind::StopAgent))
    {
        active
    } else {
        None
    }
}

// Rule — The first message must be nonterminal and belong to the interrupted turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures interrupted_first_message_rule(state, dispatched, interrupted, valid)))]
pub fn interrupted_first_message(
    state: FirstMessageDelivery,
    dispatched: Option<u64>,
    interrupted: u64,
) -> bool {
    !matches!(
        state,
        FirstMessageDelivery::Completed | FirstMessageDelivery::Failed
    ) && matches!(dispatched, Some(turn) if turn == interrupted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerStopLogs<T> {
    Empty,
    SettleFirst { turn: u64, interrupted: T },
    Publish(Vec<T>),
}

// Rule — Settle the first message for the captured turn and publish the interruption before that message.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures owner_stop_logs_rule(interruption, first, plan)))]
pub fn owner_stop_logs<T>(
    interruption: Option<(u64, T)>,
    first: Option<Option<T>>,
) -> OwnerStopLogs<T> {
    match (interruption, first) {
        (None, _) => OwnerStopLogs::Empty,
        (Some((turn, interrupted)), None) => OwnerStopLogs::SettleFirst { turn, interrupted },
        (Some((_, interrupted)), Some(None)) => {
            let mut logs = Vec::new();
            logs.push(interrupted);
            OwnerStopLogs::Publish(logs)
        }
        (Some((_, interrupted)), Some(Some(first))) => {
            let mut logs = Vec::new();
            logs.push(interrupted);
            logs.push(first);
            OwnerStopLogs::Publish(logs)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StopAcknowledgementStep<'a, T> {
    Refuse,
    CheckReceipt(T),
    ReadConversation,
    Retain(&'a str),
}

// Rule — Require a checked Stop receipt and a nonblank conversation, retaining the original conversation bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures stop_acknowledgement_step_rule(stop, kept, conversation, step)))]
pub fn stop_acknowledgement_step<'a, T>(
    stop: Option<T>,
    kept: Option<bool>,
    conversation: Option<Option<(&'a str, &'a str)>>,
) -> StopAcknowledgementStep<'a, T> {
    let Some(stop) = stop else {
        return StopAcknowledgementStep::Refuse;
    };
    match kept {
        None => return StopAcknowledgementStep::CheckReceipt(stop),
        Some(false) => return StopAcknowledgementStep::Refuse,
        Some(true) => {}
    }
    match conversation {
        None => StopAcknowledgementStep::ReadConversation,
        Some(Some((original, trimmed))) if !trimmed.is_empty() => {
            StopAcknowledgementStep::Retain(original)
        }
        Some(_) => StopAcknowledgementStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlTracking<'a, C, W> {
    Untracked,
    Track(&'a C),
    Tracked(W),
    Refused,
}

// Rule — Track only when a coordinator exists and preserve its successful custody watch.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures control_tracking_rule(coordinator, observed, step)))]
pub fn control_tracking<C, W, E>(
    coordinator: Option<&C>,
    observed: Option<Result<W, E>>,
) -> ControlTracking<'_, C, W> {
    match (coordinator, observed) {
        (None, _) => ControlTracking::Untracked,
        (Some(coordinator), None) => ControlTracking::Track(coordinator),
        (Some(_), Some(Ok(watch))) => ControlTracking::Tracked(watch),
        (Some(_), Some(Err(_))) => ControlTracking::Refused,
    }
}

// Rule — Construct a Restart request only from its executing writer and positive original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures restart_request_lease_rule(kind, phase, writer, original, valid)))]
pub fn restart_request_lease(
    kind: MajorOpKind,
    phase: OpExecPhase,
    writer: u64,
    original: u64,
) -> bool {
    matches!(kind, MajorOpKind::RestartAgent)
        && matches!(phase, OpExecPhase::Executing)
        && original > 0
        && original <= writer
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRestartSource<'a, S> {
    Refuse,
    CheckIdentity(&'a S),
    ReadConversation,
    CheckPredecessor(&'a S),
    Confirmed(&'a S),
}

// Rule — Qualify the live Restart source and nonblank conversation before asking for its exact predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures claimed_restart_source_rule(status, kind, source, identity, conversation, predecessor, step)))]
pub fn claimed_restart_source<'a, S>(
    status: AgentStatus,
    kind: MajorOpKind,
    source: Option<&'a S>,
    identity: Option<bool>,
    conversation: Option<&str>,
    predecessor: Option<bool>,
) -> ClaimedRestartSource<'a, S> {
    let Some(source) = source else {
        return ClaimedRestartSource::Refuse;
    };
    if !matches!(status, AgentStatus::Restarting) || !matches!(kind, MajorOpKind::RestartAgent) {
        return ClaimedRestartSource::Refuse;
    }
    match identity {
        None => return ClaimedRestartSource::CheckIdentity(source),
        Some(false) => return ClaimedRestartSource::Refuse,
        Some(true) => {}
    }
    let Some(trimmed_conversation) = conversation else {
        return ClaimedRestartSource::ReadConversation;
    };
    if trimmed_conversation.is_empty() {
        return ClaimedRestartSource::Refuse;
    }
    match predecessor {
        None => ClaimedRestartSource::CheckPredecessor(source),
        Some(false) => ClaimedRestartSource::Refuse,
        Some(true) => ClaimedRestartSource::Confirmed(source),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRestartWork<'a, A, S, O> {
    Conflict,
    Corrupt,
    DecodeAcceptance,
    DecodeLease(&'a A),
    QualifySource(&'a A, &'a ActiveOpLease),
    DecodeOpen(&'a S),
    CheckLedger(&'a A, &'a S, Option<&'a O>),
    Confirmed(&'a A, &'a ActiveOpLease, Option<&'a O>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimedRestartObservations<'a, A, S, O> {
    pub acceptance: Option<Option<&'a A>>,
    pub lease: Option<Option<&'a ActiveOpLease>>,
    pub source: Option<Option<&'a S>>,
    pub open: Option<Option<&'a O>>,
    pub ledger: Option<bool>,
}

// Rule — Read the actual claimed Restart acceptance, lease and source before the Open ledger.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures claimed_restart_work_rule(status, stop, observations, step)))]
pub fn claimed_restart_work<'a, R, A, S, O>(
    status: AgentStatus,
    stop: Option<&R>,
    observations: &ClaimedRestartObservations<'a, A, S, O>,
) -> ClaimedRestartWork<'a, A, S, O> {
    if !matches!(status, AgentStatus::Restarting) || stop.is_some() {
        return ClaimedRestartWork::Conflict;
    }
    let acceptance = match observations.acceptance {
        None => return ClaimedRestartWork::DecodeAcceptance,
        Some(None) => return ClaimedRestartWork::Corrupt,
        Some(Some(acceptance)) => acceptance,
    };
    let lease = match observations.lease {
        None => return ClaimedRestartWork::DecodeLease(acceptance),
        Some(None) => return ClaimedRestartWork::Corrupt,
        Some(Some(lease)) => lease,
    };
    let source = match observations.source {
        None => return ClaimedRestartWork::QualifySource(acceptance, lease),
        Some(None) => return ClaimedRestartWork::Corrupt,
        Some(Some(source)) => source,
    };
    let Some(open) = observations.open else {
        return ClaimedRestartWork::DecodeOpen(source);
    };
    match observations.ledger {
        None => ClaimedRestartWork::CheckLedger(acceptance, source, open),
        Some(false) => ClaimedRestartWork::Corrupt,
        Some(true) => ClaimedRestartWork::Confirmed(acceptance, lease, open),
    }
}
