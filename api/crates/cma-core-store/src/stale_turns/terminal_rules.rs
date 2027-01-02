//! Decisions for observing a turn and using its original runtime's terminal evidence.

use crate::stale_turns::rules::CheckEnd;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OBSERVATION_TIMEOUT: &str = "observation_timeout";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TERMINAL_TIMEOUT: &str = "terminal_investigation_timeout";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckAction<'a> {
    Clear(CheckEnd),
    Report { reason: &'a str, end: CheckEnd },
}

// Rule — A completed check clears its old report. Only an observation or terminal timeout cuts the page short. Other holds leave the turn open.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures turn_check_end_rule(result, action)))]
pub fn check_end(result: Result<CheckEnd, &str>) -> CheckAction<'_> {
    match result {
        Ok(end) => CheckAction::Clear(end),
        Err(reason) => CheckAction::Report {
            reason,
            end: if reason == OBSERVATION_TIMEOUT || reason == TERMINAL_TIMEOUT {
                CheckEnd::OutOfTime
            } else {
                CheckEnd::Open
            },
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckMode {
    Observe,
    Ask,
    Stop,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvestigationPlan {
    pub for_terminal: bool,
    pub prewrite_only: bool,
}

// Rule — An observation alone has no producer route. An early question keeps the prewrite restriction even when the observation did not set it.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures turn_investigation_rule(mode, observed_prewrite, plan)))]
pub fn investigation_plan(mode: CheckMode, observed_prewrite: bool) -> InvestigationPlan {
    InvestigationPlan {
        for_terminal: !matches!(mode, CheckMode::Observe),
        prewrite_only: observed_prewrite || matches!(mode, CheckMode::Ask),
    }
}

// Rule — An early hold reports its original reason and leaves no check. Otherwise keep the selected check.
#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures turn_select_check_rule(check, hold, selection)))]
pub fn select_check<P>(check: P, hold: Option<&str>) -> (Option<P>, Option<&str>) {
    match hold {
        Some(reason) => (None, Some(reason)),
        None => (Some(check), None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationUse {
    Investigate,
    ConfirmStop,
    ConfirmSettlement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnObservation<'a, T> {
    Progressing,
    Hold(&'a str),
    Quiet(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationAction<'a, T> {
    Open,
    Hold(&'a str),
    Continue(T),
}

// Rule — Only a quiet observation continues. A Stop refresh needs the same quiet turn. A settlement refresh preserves a specific hold or progress.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures turn_observation_action_rule(purpose, answer, action)))]
pub fn observation_action<T>(
    purpose: ObservationUse,
    answer: TurnObservation<'_, T>,
) -> ObservationAction<'_, T> {
    match answer {
        TurnObservation::Quiet(value) => ObservationAction::Continue(value),
        _ if matches!(purpose, ObservationUse::ConfirmStop) => {
            ObservationAction::Hold("identity_changed")
        }
        TurnObservation::Hold(reason) => ObservationAction::Hold(reason),
        TurnObservation::Progressing if matches!(purpose, ObservationUse::Investigate) => {
            ObservationAction::Open
        }
        TurnObservation::Progressing => ObservationAction::Hold("progressing"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclineCheck {
    Stream {
        stop_requested: bool,
        has_stream: bool,
    },
    Assembly {
        may_ask_now: bool,
        empty: Option<bool>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclineAction {
    Skip,
    ReadClock,
    Ask,
}

// Rule — Only an unstopped turn with a stream samples the early-question clock. Ask only after that clock permits the question and a present checkpoint has an empty assembly.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures turn_decline_action_rule(check, action)))]
pub fn decline_action(check: DeclineCheck) -> DeclineAction {
    match check {
        DeclineCheck::Stream {
            stop_requested: false,
            has_stream: true,
        } => DeclineAction::ReadClock,
        DeclineCheck::Assembly {
            may_ask_now: true,
            empty: Some(true),
        } => DeclineAction::Ask,
        _ => DeclineAction::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProducerRefusal {
    Unsupported,
    CanonicalResult,
    Unconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofKind {
    Unwritten,
    Stopped,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalAnswer<T> {
    Decline {
        prewrite_only: bool,
        answer: Option<Result<T, ProducerRefusal>>,
    },
    Seal {
        answer: Result<T, ProducerRefusal>,
        empty: Option<bool>,
    },
    Stop(Result<(), ProducerRefusal>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalAction<T> {
    UseProof { kind: ProofKind, value: T },
    ReadSeal,
    RefreshForStop,
    Hold(&'static str),
}

// Rule — A proof carries its original kind and value. An early question without proof never reads a seal or requests a Stop. Canonical results and known partial output hold before any Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures turn_terminal_action_rule(answer, action)))]
pub fn terminal_action<T>(answer: TerminalAnswer<T>) -> TerminalAction<T> {
    match answer {
        TerminalAnswer::Decline {
            answer: Some(Ok(value)),
            ..
        } => TerminalAction::UseProof {
            kind: ProofKind::Unwritten,
            value,
        },
        TerminalAnswer::Decline {
            answer: Some(Err(ProducerRefusal::CanonicalResult)),
            ..
        }
        | TerminalAnswer::Seal {
            answer: Err(ProducerRefusal::CanonicalResult),
            ..
        }
        | TerminalAnswer::Stop(Err(ProducerRefusal::CanonicalResult)) => {
            TerminalAction::Hold("canonical_result")
        }
        TerminalAnswer::Decline {
            prewrite_only: true,
            answer: Some(Err(ProducerRefusal::Unsupported)),
        }
        | TerminalAnswer::Seal {
            answer: Err(ProducerRefusal::Unsupported),
            ..
        } => TerminalAction::Hold("producer_seal_unavailable"),
        TerminalAnswer::Decline {
            prewrite_only: true,
            ..
        }
        | TerminalAnswer::Stop(Err(_)) => TerminalAction::Hold("producer_seal_unconfirmed"),
        TerminalAnswer::Decline { .. } => TerminalAction::ReadSeal,
        TerminalAnswer::Seal {
            answer: Ok(value), ..
        } => TerminalAction::UseProof {
            kind: ProofKind::Stopped,
            value,
        },
        TerminalAnswer::Seal {
            answer: Err(ProducerRefusal::Unconfirmed),
            empty: Some(false),
        } => TerminalAction::Hold("output_uncommitted"),
        TerminalAnswer::Seal {
            answer: Err(ProducerRefusal::Unconfirmed),
            empty: None | Some(true),
        } => TerminalAction::RefreshForStop,
        TerminalAnswer::Stop(Ok(())) => TerminalAction::Hold("producer_stop_pending"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofCheck {
    Identity {
        kind: ProofKind,
        matches_unwritten: bool,
        matches_admitted_stop: bool,
        our_stop_key: bool,
    },
    Size {
        bytes_read: usize,
        encoded_bytes: usize,
        limit: usize,
    },
}

// Rule — A terminal proof must match the original target. An unwritten receipt must name our exact Stop key. Both byte counts must fit the inclusive budget.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures turn_terminal_proof_rule(check, valid)))]
pub fn proof_valid(check: ProofCheck) -> bool {
    match check {
        ProofCheck::Identity {
            kind,
            matches_unwritten,
            matches_admitted_stop,
            our_stop_key,
        } => match kind {
            ProofKind::Unwritten => matches_unwritten && our_stop_key,
            ProofKind::Stopped => matches_admitted_stop,
        },
        ProofCheck::Size {
            bytes_read,
            encoded_bytes,
            limit,
        } => bytes_read <= limit && encoded_bytes <= limit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnFence {
    Targets { same_turn: bool, same_receipt: bool },
    SettlementTarget(bool),
    StopKey(bool),
    Recorder(bool),
}

// Rule — Refuse a changed target, receipt target or Stop key before looking up the recorder. A missing recorder then refuses the effect.
#[cfg_attr(verus_keep_ghost, verus_spec(passed => ensures turn_terminal_fence_rule(check, passed)))]
pub fn terminal_fence(check: TurnFence) -> Result<(), &'static str> {
    match check {
        TurnFence::Targets {
            same_turn: false, ..
        }
        | TurnFence::Targets {
            same_receipt: false,
            ..
        }
        | TurnFence::SettlementTarget(false)
        | TurnFence::StopKey(false) => Err("identity_changed"),
        TurnFence::Recorder(false) => Err("recorder_unavailable"),
        _ => Ok(()),
    }
}

// Rule — A settlement conflict keeps its own outcome. Other unsettled writes remain unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures turn_settlement_hold_rule(conflict, reason)))]
pub fn settlement_hold(conflict: bool) -> &'static str {
    if conflict {
        "terminal_conflict"
    } else {
        "terminal_unconfirmed"
    }
}
