//! Decide which stale turns are probed, why a probe holds and when a turn is quiet.

use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NO_PROGRESS_SECONDS: u64 = 15 * 60;
/// This grace period only schedules a probe. Only the producer seal can end the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STOP_GRACE_SECONDS: u64 = 15;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_KEY_BYTES: usize = 256;

/// The stored fields of one open command row that select a probe.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ProbeRow<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub age: u64,
    pub delivery: Option<&'a str>,
    pub status: Option<&'a str>,
    pub turn: u64,
    pub cancelled_turn: Option<u64>,
    pub target: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProbeSelection<'a> {
    Ignore,
    Response,
    Stop { response: &'a str },
}

/// What the records say about one message send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenSend {
    /// The send was admitted, and no result was recorded.
    Fenced,
    /// The writer ended without knowing whether the input arrived.
    Unclear,
    /// The write or the execution was confirmed.
    Received,
    /// The send has its final result, or its delivery cannot be read.
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldReason {
    CanonicalResult,
    DeliveryUncertain,
    IdentityChanged,
    ApprovalPending,
    AgentControlPending,
    ParentControlPending,
    RuntimeIdentityUnavailable,
    OutputUncommitted,
}

/// The command, the Agent, the turn and the runtime generation of one dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TurnIdentity<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub turn: u64,
    pub generation: u64,
}

/// The stored response command. `dispatch` is absent before the first write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ResponseEvidence<'a> {
    pub status: AgentResponseStatus,
    pub command: &'a str,
    pub agent: &'a str,
    pub kind: &'a str,
    pub dispatch: Option<TurnIdentity<'a>>,
}

/// The stored Agent beside the response command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AgentEvidence {
    pub response: AgentResponseStatus,
    pub delivery_allows_probe: bool,
    pub active_turn: Option<u64>,
    pub generation: Option<u64>,
    pub owner_matches: bool,
    pub status: AgentStatus,
    pub operation_blocks: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentEvidence<'a> {
    pub owner: &'a str,
    pub agent_owner: &'a str,
    pub status: SandboxStatus,
    pub credential_pending: bool,
    pub operation_in_flight: bool,
    pub boot_known: bool,
}

/// The retained checkpoint: whether it belongs to the Agent, and what it still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CheckpointEvidence {
    pub matches_agent: bool,
    pub assembling: bool,
    pub sealed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnQuiet {
    Progressing,
    Quiet { prewrite_only: bool },
}

// Rule — A stored key is probed only when it is not empty and fits the bound.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures probe_key_rule(bytes, usable)))]
pub fn key_is_usable(bytes: usize) -> bool {
    0 < bytes && bytes <= MAX_KEY_BYTES
}

// Rule — A message is probed after the long wait, after the grace period when its write was never acknowledged, and at once when its writer ended without knowing whether it arrived. A stop is probed after the grace period for the exact cancelled turn of another command.
#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures probe_selection_rule(row, selection)))]
pub fn probe_selection<'a>(row: ProbeRow<'a>) -> ProbeSelection<'a> {
    let fenced = match row.delivery {
        Some(delivery) => delivery == "dispatch_fenced",
        None => false,
    };
    let confirmed = match row.delivery {
        Some(delivery) => delivery == "write_confirmed",
        None => false,
    };
    let unclear = match row.delivery {
        Some(delivery) => delivery == "recovery_required",
        None => false,
    };
    let running = match row.status {
        Some(status) => status == "in_progress",
        None => false,
    };
    let after_grace = row.age >= STOP_GRACE_SECONDS;
    if row.kind == "message" {
        return if row.age >= NO_PROGRESS_SECONDS || (after_grace && fenced) || unclear {
            ProbeSelection::Response
        } else {
            ProbeSelection::Ignore
        };
    }
    let cancels_turn = match row.cancelled_turn {
        Some(turn) => turn == row.turn,
        None => false,
    };
    if row.kind != "interrupt"
        || !after_grace
        || !running
        || !(fenced || confirmed)
        || !cancels_turn
    {
        return ProbeSelection::Ignore;
    }
    match row.target {
        Some(response) => {
            if response == row.id {
                ProbeSelection::Ignore
            } else {
                ProbeSelection::Stop { response }
            }
        }
        None => ProbeSelection::Ignore,
    }
}

// Rule — A pending approval holds first. A received send is probed, and one without a confirmed write only when the runtime can be asked about it. A closed send is held.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures early_hold_rule(status, send, can_ask, hold)))]
pub fn early_hold(status: Option<&str>, send: OpenSend, can_ask: bool) -> Option<HoldReason> {
    if let Some(status) = status {
        if status == "waiting_action" {
            return Some(HoldReason::ApprovalPending);
        }
    }
    let probed = match send {
        OpenSend::Received => true,
        OpenSend::Fenced | OpenSend::Unclear => can_ask,
        OpenSend::Closed => false,
    };
    if probed {
        None
    } else {
        Some(HoldReason::DeliveryUncertain)
    }
}

// Rule — The response command must still be the open message of the exact dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures response_hold_rule(candidate, response, hold)))]
pub fn response_hold(
    candidate: TurnIdentity<'_>,
    response: ResponseEvidence<'_>,
) -> Option<HoldReason> {
    if matches!(
        response.status,
        AgentResponseStatus::Completed
            | AgentResponseStatus::Failed
            | AgentResponseStatus::Cancelled
    ) {
        return Some(HoldReason::CanonicalResult);
    }
    let dispatch = match response.dispatch {
        Some(dispatch) => dispatch,
        None => return Some(HoldReason::DeliveryUncertain),
    };
    if response.agent != candidate.agent
        || response.command != candidate.command
        || response.kind != "send_message"
        || dispatch.command != candidate.command
        || dispatch.agent != candidate.agent
        || dispatch.turn != candidate.turn
        || dispatch.generation != candidate.generation
    {
        return Some(HoldReason::IdentityChanged);
    }
    if matches!(response.status, AgentResponseStatus::WaitingAction) {
        return Some(HoldReason::ApprovalPending);
    }
    None
}

// Rule — The Agent must still work on the exact turn and generation, without a control that blocks it.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures agent_hold_rule(turn, generation, agent, hold)))]
pub fn agent_hold(turn: u64, generation: u64, agent: AgentEvidence) -> Option<HoldReason> {
    if !matches!(agent.response, AgentResponseStatus::InProgress) || !agent.delivery_allows_probe {
        return Some(HoldReason::DeliveryUncertain);
    }
    let same_turn = match agent.active_turn {
        Some(active) => active == turn,
        None => false,
    };
    let same_generation = match agent.generation {
        Some(current) => current == generation,
        None => false,
    };
    if !same_turn || !same_generation || !agent.owner_matches {
        return Some(HoldReason::IdentityChanged);
    }
    if matches!(agent.status, AgentStatus::WaitingApproval) {
        return Some(HoldReason::ApprovalPending);
    }
    if !matches!(agent.status, AgentStatus::Working) || agent.operation_blocks {
        return Some(HoldReason::AgentControlPending);
    }
    None
}

// Rule — The parent must be Active under the same owner, without a pending credential or operation, and its runtime must have a boot identity.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures parent_hold_rule(parent, hold)))]
pub fn parent_hold(parent: ParentEvidence<'_>) -> Option<HoldReason> {
    if parent.owner != parent.agent_owner
        || !matches!(parent.status, SandboxStatus::Active)
        || parent.credential_pending
        || parent.operation_in_flight
    {
        return Some(HoldReason::ParentControlPending);
    }
    if !parent.boot_known {
        return Some(HoldReason::RuntimeIdentityUnavailable);
    }
    None
}

// Rule — A retained checkpoint must belong to the Agent. While it assembles output, only a terminal probe of a sealed checkpoint goes on.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures checkpoint_hold_rule(checkpoint, for_terminal, hold)))]
pub fn checkpoint_hold(
    checkpoint: Option<CheckpointEvidence>,
    for_terminal: bool,
) -> Option<HoldReason> {
    match checkpoint {
        Some(retained) => {
            if !retained.matches_agent
                || (retained.assembling && !(for_terminal && retained.sealed))
            {
                Some(HoldReason::OutputUncommitted)
            } else {
                None
            }
        }
        None => None,
    }
}

// Rule — A turn is quiet after the long wait, for a requested stop, or when its input was never acknowledged and a sealed checkpoint holds no open output. The last case waits for the grace period, unless the writer of the Agent's operation has already ended.
#[cfg_attr(verus_keep_ghost, verus_spec(quiet => ensures quiet_turn_rule(age, stop_requested, for_terminal, awaiting_input, operation, checkpoint, quiet)))]
pub fn quiet_turn(
    age: u64,
    stop_requested: bool,
    for_terminal: bool,
    awaiting_input: bool,
    operation: Option<OpenSend>,
    checkpoint: Option<CheckpointEvidence>,
) -> TurnQuiet {
    let settled = match checkpoint {
        Some(retained) => retained.sealed && !retained.assembling,
        None => false,
    };
    let idle = age >= NO_PROGRESS_SECONDS;
    let writer_ended = matches!(operation, Some(OpenSend::Unclear));
    if idle
        || stop_requested
        || ((age >= STOP_GRACE_SECONDS || writer_ended)
            && for_terminal
            && awaiting_input
            && settled)
    {
        TurnQuiet::Quiet {
            prewrite_only: !idle && !stop_requested,
        }
    } else {
        TurnQuiet::Progressing
    }
}

// Rule — Every hold keeps its reported reason.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures hold_name_rule(reason, name)))]
pub fn hold_name(reason: HoldReason) -> &'static str {
    match reason {
        HoldReason::CanonicalResult => "canonical_result",
        HoldReason::DeliveryUncertain => "delivery_uncertain",
        HoldReason::IdentityChanged => "identity_changed",
        HoldReason::ApprovalPending => "approval_pending",
        HoldReason::AgentControlPending => "agent_control_pending",
        HoldReason::ParentControlPending => "parent_control_pending",
        HoldReason::RuntimeIdentityUnavailable => "runtime_identity_unavailable",
        HoldReason::OutputUncommitted => "output_uncommitted",
    }
}

// Rule — The delivery that was observed counts before the dispatched one.
#[cfg_attr(verus_keep_ghost, verus_spec(delivery => ensures newest_delivery_rule(observed, dispatched, delivery)))]
pub fn newest_delivery<'a>(
    observed: Option<&'a str>,
    dispatched: Option<&'a str>,
) -> Option<&'a str> {
    match observed {
        Some(observed) => Some(observed),
        None => dispatched,
    }
}

/// The next step for the stop that the candidate names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopCheck {
    Passed,
    ReadControl,
    Hold(HoldReason),
}

/// What the row of the requested stop showed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopRow {
    Unread,
    Missing,
    Read { is_requested_stop: bool },
}

// Rule — A requested stop waits for the existing seal and must still be the exact stored one. Without its row the identity has changed.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures stop_check_rule(requested, seal_exists, row, next)))]
pub fn stop_check(requested: bool, seal_exists: bool, row: StopRow) -> StopCheck {
    if !requested {
        return StopCheck::Passed;
    }
    if !seal_exists {
        return StopCheck::Hold(HoldReason::AgentControlPending);
    }
    match row {
        StopRow::Unread => StopCheck::ReadControl,
        StopRow::Missing => StopCheck::Hold(HoldReason::IdentityChanged),
        StopRow::Read { is_requested_stop } => {
            if is_requested_stop {
                StopCheck::Passed
            } else {
                StopCheck::Hold(HoldReason::AgentControlPending)
            }
        }
    }
}

// Rule — Only the terminal reconciliation of a send that was not received may look past a Stop of its turn.
#[cfg_attr(verus_keep_ghost, verus_spec(looks_past => ensures unconfirmed_turn_rule(for_terminal, not_received, turn, looks_past)))]
pub fn unconfirmed_turn(for_terminal: bool, not_received: bool, turn: Option<u64>) -> Option<u64> {
    if for_terminal && not_received {
        turn
    } else {
        None
    }
}

/// A Stop of one turn without a dispatch of its own. It still waits for the send of that turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WaitingStop {
    pub kind: &'static str,
    pub turn: i64,
}

/// Which stored commands of the Agent are other open controls.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OtherControls {
    pub open: [&'static str; 3],
    pub except_kind: &'static str,
    pub except_stop: bool,
    pub except_waiting: Option<WaitingStop>,
}

// Rule — Every open control counts, except a message, the stop under investigation and a Stop that still waits for the unconfirmed send of its turn.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures other_controls_rule(stop_requested, unconfirmed_turn, plan)))]
pub fn other_controls_plan(stop_requested: bool, unconfirmed_turn: Option<u64>) -> OtherControls {
    OtherControls {
        open: ["queued", "in_progress", "waiting_action"],
        except_kind: "message",
        except_stop: stop_requested,
        except_waiting: match unconfirmed_turn {
            Some(turn) if turn <= i64::MAX as u64 => Some(WaitingStop {
                kind: "interrupt",
                turn: turn as i64,
            }),
            _ => None,
        },
    }
}

// Rule — Any other open control holds the turn.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures other_control_hold_rule(found, hold)))]
pub fn other_control_hold(found: bool) -> Option<HoldReason> {
    if found {
        Some(HoldReason::AgentControlPending)
    } else {
        None
    }
}

/// The facts of the snapshot become available in this order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ObserveStep<'a> {
    Reading(bool),
    CommandRow(bool),
    Response {
        candidate: TurnIdentity<'a>,
        evidence: ResponseEvidence<'a>,
    },
    AgentRow(bool),
    Agent {
        turn: u64,
        generation: u64,
        evidence: AgentEvidence,
    },
    Stop {
        requested: bool,
        seal: bool,
        row: StopRow,
    },
    OtherControls {
        found: bool,
        conversation_present: bool,
    },
    ParentRow(bool),
    Parent(ParentEvidence<'a>),
    Checkpoint {
        retained: Option<CheckpointEvidence>,
        terminal: bool,
    },
    History(Result<u64, &'static str>),
    Quiet {
        age: u64,
        stop_requested: bool,
        terminal: bool,
        awaiting_input: bool,
        operation: Option<OpenSend>,
        retained: Option<CheckpointEvidence>,
    },
}

/// The first refusal, or the next action on the same snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ObserveAction {
    InvalidReading,
    Hold(&'static str),
    ReadCommand,
    DecodeCommand,
    ReadAgent,
    DecodeAgent,
    CheckStop,
    ReadStop,
    ReadControls,
    ReadParent,
    DecodeParent,
    ReadCheckpoint,
    ReadHistory,
    DecideQuiet(u64),
    Progressing,
    Quiet { prewrite_only: bool },
}

// Rule — Advance from the matching reading through the exact response, Agent, controls, parent and history, stopping at the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures observe_turn_rule(step, action)))]
pub fn observe_turn(step: ObserveStep<'_>) -> ObserveAction {
    match step {
        ObserveStep::Reading(matches) => {
            if matches {
                ObserveAction::ReadCommand
            } else {
                ObserveAction::InvalidReading
            }
        }
        ObserveStep::CommandRow(found) => {
            if found {
                ObserveAction::DecodeCommand
            } else {
                ObserveAction::Hold("command_unavailable")
            }
        }
        ObserveStep::Response {
            candidate,
            evidence,
        } => match response_hold(candidate, evidence) {
            Some(reason) => ObserveAction::Hold(hold_name(reason)),
            None => ObserveAction::ReadAgent,
        },
        ObserveStep::AgentRow(found) => {
            if found {
                ObserveAction::DecodeAgent
            } else {
                ObserveAction::Hold("agent_unavailable")
            }
        }
        ObserveStep::Agent {
            turn,
            generation,
            evidence,
        } => match agent_hold(turn, generation, evidence) {
            Some(reason) => ObserveAction::Hold(hold_name(reason)),
            None => ObserveAction::CheckStop,
        },
        ObserveStep::Stop {
            requested,
            seal,
            row,
        } => match stop_check(requested, seal, row) {
            StopCheck::Passed => ObserveAction::ReadControls,
            StopCheck::ReadControl => ObserveAction::ReadStop,
            StopCheck::Hold(reason) => ObserveAction::Hold(hold_name(reason)),
        },
        ObserveStep::OtherControls {
            found,
            conversation_present,
        } => match other_control_hold(found) {
            Some(reason) => ObserveAction::Hold(hold_name(reason)),
            None if !conversation_present => {
                ObserveAction::Hold(hold_name(HoldReason::IdentityChanged))
            }
            None => ObserveAction::ReadParent,
        },
        ObserveStep::ParentRow(found) => {
            if found {
                ObserveAction::DecodeParent
            } else {
                ObserveAction::Hold("parent_unavailable")
            }
        }
        ObserveStep::Parent(parent) => match parent_hold(parent) {
            Some(reason) => ObserveAction::Hold(hold_name(reason)),
            None => ObserveAction::ReadCheckpoint,
        },
        ObserveStep::Checkpoint { retained, terminal } => match checkpoint_hold(retained, terminal)
        {
            Some(reason) => ObserveAction::Hold(hold_name(reason)),
            None => ObserveAction::ReadHistory,
        },
        ObserveStep::History(progress) => match progress {
            Ok(age) => ObserveAction::DecideQuiet(age),
            Err(reason) => ObserveAction::Hold(reason),
        },
        ObserveStep::Quiet {
            age,
            stop_requested,
            terminal,
            awaiting_input,
            operation,
            retained,
        } => {
            match quiet_turn(
                age,
                stop_requested,
                terminal,
                awaiting_input,
                operation,
                retained,
            ) {
                TurnQuiet::Progressing => ObserveAction::Progressing,
                TurnQuiet::Quiet { prewrite_only } => ObserveAction::Quiet { prewrite_only },
            }
        }
    }
}
