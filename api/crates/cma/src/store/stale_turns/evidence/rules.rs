//! Decide why a probe of an open turn holds and when the turn is quiet.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NO_PROGRESS_SECONDS: u64 = 15 * 60;
/// This grace period only schedules a probe. Only the producer seal can end the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STOP_GRACE_SECONDS: u64 = 15;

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
    DeliveryUncertain,
    ApprovalPending,
}

/// What the retained checkpoint still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CheckpointEvidence {
    pub assembling: bool,
    pub sealed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnQuiet {
    Progressing,
    Quiet { prewrite_only: bool },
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

// Rule — Every hold keeps its reported reason.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures hold_name_rule(reason, name)))]
pub fn hold_name(reason: HoldReason) -> &'static str {
    match reason {
        HoldReason::DeliveryUncertain => "delivery_uncertain",
        HoldReason::ApprovalPending => "approval_pending",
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
