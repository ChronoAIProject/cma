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
    HistoryBudget,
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
    pub is_message: bool,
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

// Rule — A message is probed after the long wait, or after the grace period when its write was never acknowledged. A stop is probed after the grace period for the exact cancelled turn of another command.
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
    let running = match row.status {
        Some(status) => status == "in_progress",
        None => false,
    };
    let after_grace = row.age >= STOP_GRACE_SECONDS;
    if row.kind == "message" {
        return if row.age >= NO_PROGRESS_SECONDS || (after_grace && fenced) {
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

// Rule — A pending approval holds first, and a row without work is not held here. An acknowledged write is probed, and an unacknowledged one only when the terminal reconciliation can seal it.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures early_hold_rule(status, work_stored, delivery, terminal_enabled, hold)))]
pub fn early_hold(
    status: Option<&str>,
    work_stored: bool,
    delivery: Option<&str>,
    terminal_enabled: bool,
) -> Option<HoldReason> {
    if let Some(status) = status {
        if status == "waiting_action" {
            return Some(HoldReason::ApprovalPending);
        }
    }
    if !work_stored {
        return None;
    }
    let probed = match delivery {
        Some(delivery) => {
            delivery == "write_confirmed"
                || delivery == "execution_observed"
                || (delivery == "dispatch_fenced" && terminal_enabled)
        }
        None => false,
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
        || !response.is_message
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

// Rule — The turn may span at most the bounded number of log rows.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures history_hold_rule(turn, head, maximum, hold)))]
pub fn history_hold(turn: u64, head: u64, maximum: u64) -> Option<HoldReason> {
    if head < turn || head - turn >= maximum {
        Some(HoldReason::HistoryBudget)
    } else {
        None
    }
}

// Rule — A turn is quiet after the long wait, for a requested stop, or after the grace period when its input was never acknowledged and a sealed checkpoint holds no open output.
#[cfg_attr(verus_keep_ghost, verus_spec(quiet => ensures quiet_turn_rule(age, stop_requested, for_terminal, awaiting_input, checkpoint, quiet)))]
pub fn quiet_turn(
    age: u64,
    stop_requested: bool,
    for_terminal: bool,
    awaiting_input: bool,
    checkpoint: Option<CheckpointEvidence>,
) -> TurnQuiet {
    let settled = match checkpoint {
        Some(retained) => retained.sealed && !retained.assembling,
        None => false,
    };
    let idle = age >= NO_PROGRESS_SECONDS;
    if idle
        || stop_requested
        || (age >= STOP_GRACE_SECONDS && for_terminal && awaiting_input && settled)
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
        HoldReason::HistoryBudget => "history_budget",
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

/// Which stored commands of the Agent are other open controls.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OtherControls {
    pub open: [&'static str; 3],
    pub except_kind: &'static str,
    pub except_stop: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures other_controls_rule(stop_requested, plan)))]
pub fn other_controls_plan(stop_requested: bool) -> OtherControls {
    OtherControls {
        open: ["queued", "in_progress", "waiting_action"],
        except_kind: "message",
        except_stop: stop_requested,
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
