//! Evidence and settlement for an Interrupt whose target turn has ended.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::super::reconciliation_reason::Reason;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The Agent and log entries that a retirement writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Proposal<'a, Agent, Logs> {
    pub agent: &'a Agent,
    pub logs: &'a Logs,
}

// Rule — Under durable ownership, only the exact derived retirement of the latest turn may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a Agent, right: &'a Agent| #[trigger] same_agent.requires((left, right)),
        forall |left: &'a Logs, right: &'a Logs| #[trigger] same_logs.requires((left, right)),
    ensures ended_interrupt_proposal(owned, latest_turn, operation_turn, proposed, expected, same_agent, same_logs, result),
))]
pub fn accepts_proposal<
    'a,
    Agent,
    Logs,
    SameAgent: Fn(&'a Agent, &'a Agent) -> bool,
    SameLogs: Fn(&'a Logs, &'a Logs) -> bool,
>(
    owned: bool,
    latest_turn: Option<u64>,
    operation_turn: u64,
    proposed: Proposal<'a, Agent, Logs>,
    expected: Proposal<'a, Agent, Logs>,
    same_agent: SameAgent,
    same_logs: SameLogs,
) -> bool {
    owned
        && matches!(latest_turn, Some(turn) if turn == operation_turn)
        && same_agent(proposed.agent, expected.agent)
        && same_logs(proposed.logs, expected.logs)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RowRefusal {
    Conflict,
    Corrupt,
}

// Rule — One operation has exactly one command. No row is a conflict and a second row is corruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_sole_row(first, second, result)))]
pub fn sole_row<Row>(first: Option<Row>, second: Option<Row>) -> Result<Row, RowRefusal> {
    match (first, second) {
        (None, _) => Err(RowRefusal::Conflict),
        (Some(_), Some(_)) => Err(RowRefusal::Corrupt),
        (Some(row), None) => Ok(row),
    }
}

/// The stored command fields that bind a Stop to its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopCommand<'a> {
    pub interrupt: bool,
    pub person: Option<&'a str>,
    pub event_cursor: u64,
    pub blocked: bool,
    pub recheck: Option<Reason>,
}

// Rule — Only the Agent owner's Interrupt admitted from its turn up to its operation retires. A park must record a changed turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_command(command, agent_owner, turn, operation, result)))]
pub fn retires_command(
    command: StopCommand<'_>,
    agent_owner: &str,
    turn: u64,
    operation: u64,
) -> bool {
    command.interrupt
        && matches!(command.person, Some(subject) if subject == agent_owner)
        && turn <= command.event_cursor
        && command.event_cursor < operation
        && (!command.blocked || matches!(command.recheck, Some(Reason::StopResponseTurnChanged)))
}

/// The identities that a guarded dispatch audit shares with its command and Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DispatchAuthority<Value> {
    pub dispatch: Option<Value>,
    pub agent: Value,
    pub owner: Value,
    pub actor: Value,
    pub source: Value,
    pub credential: Value,
    pub kind: Value,
    pub sandbox: Option<Value>,
    pub revision: u64,
}

// Rule — The audit names the same dispatch, Agent, authority, kind and Sandbox at no later command revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a Value, right: &'a Value| #[trigger] same.requires((left, right)),
    ensures ended_interrupt_audit(audit, command, same, result),
))]
pub fn audit_matches<'a, Value, Same: Fn(&'a Value, &'a Value) -> bool>(
    audit: &'a DispatchAuthority<Value>,
    command: &'a DispatchAuthority<Value>,
    same: Same,
) -> bool {
    let (Some(audited), Some(dispatched)) = (&audit.dispatch, &command.dispatch) else {
        return false;
    };
    let (Some(audited_sandbox), Some(sandbox)) = (&audit.sandbox, &command.sandbox) else {
        return false;
    };
    audit.revision <= command.revision
        && same(audited, dispatched)
        && same(&audit.agent, &command.agent)
        && same(&audit.owner, &command.owner)
        && same(&audit.actor, &command.actor)
        && same(&audit.source, &command.source)
        && same(&audit.credential, &command.credential)
        && same(&audit.kind, &command.kind)
        && same(audited_sandbox, sandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StopTarget<Guarded> {
    Untargeted,
    Guarded(Guarded),
    Unproven,
}

// Rule — A checked cancellation names its target. A retained target without that receipt is unproven.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_target_kind(guarded, retained, result)))]
pub fn stop_target<Guarded, Retained>(
    guarded: Option<Guarded>,
    retained: Option<Retained>,
) -> StopTarget<Guarded> {
    match (guarded, retained) {
        (Some(guarded), _) => StopTarget::Guarded(guarded),
        (None, Some(_)) => StopTarget::Unproven,
        (None, None) => StopTarget::Untargeted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEnd {
    Completed,
    Failed,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseState {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DispatchPosition {
    pub generation: u64,
    pub sequence: u64,
}

// Rule — The target belongs to this Agent, agrees with how its turn ended, and ran earlier in the same runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_target(bound_agent, agent, end, response, dispatch, operation, result)))]
pub fn target_ended(
    bound_agent: &str,
    agent: &str,
    end: TurnEnd,
    response: ResponseState,
    dispatch: Option<DispatchPosition>,
    operation: DispatchPosition,
) -> bool {
    let agrees = match (end, response) {
        (TurnEnd::Other, _) => false,
        (_, ResponseState::Queued | ResponseState::InProgress | ResponseState::WaitingAction) => {
            true
        }
        (TurnEnd::Completed, ResponseState::Completed) => true,
        (TurnEnd::Failed, ResponseState::Failed) => true,
        _ => false,
    };
    bound_agent == agent
        && agrees
        && matches!(dispatch, Some(dispatch)
            if dispatch.generation == operation.generation && dispatch.sequence < operation.sequence)
}

// Rule — The lane still holds the command's own lease, or neither holds one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a Lease, right: &'a Lease| #[trigger] same.requires((left, right)),
    ensures ended_interrupt_lease(lane, command, same, result),
))]
pub fn keeps_lease<'a, Lease, Same: Fn(&'a Lease, &'a Lease) -> bool>(
    lane: Option<&'a Lease>,
    command: Option<&'a Lease>,
    same: Same,
) -> bool {
    match (lane, command) {
        (None, None) => true,
        (Some(lane), Some(command)) => same(lane, command),
        _ => false,
    }
}

/// The guarded command write and the leases that remain after it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Retirement<At, Lease> {
    pub expected_revision: u64,
    pub revision: u64,
    pub failed_at: At,
    pub command_lease: Option<Lease>,
    pub lane_lease: Option<Lease>,
}

// Rule — Write the next revision over the observed one, fail at the turn's end and release both leases. A full counter is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_retirement(revision, ended_at, result)))]
pub fn retirement<At, Lease>(revision: u64, ended_at: At) -> Option<Retirement<At, Lease>> {
    let next = revision.checked_add(1)?;
    Some(Retirement {
        expected_revision: revision,
        revision: next,
        failed_at: ended_at,
        command_lease: None,
        lane_lease: None,
    })
}
