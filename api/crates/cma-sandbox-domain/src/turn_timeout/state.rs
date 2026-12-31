//! Transitions of a stored turn timeout, decided from its scalar state.
use serde::{Deserialize, Serialize};

use super::approval::resolution::ApprovalResolution;
use super::approval::waits::later;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("state_spec.rs");

/// A policy class does not assert that an external operation was never sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnTimeoutCause {
    ServiceDeadline,
    ApprovalBudget,
    ApprovalDenied,
    ApprovalExpired,
    ApprovalDisconnected,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutEffectState {
    Unknown,
    Dispatched,
    NotSent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutDisposition {
    Dormant,
    Armed,
    Terminal {
        committed_at_ms: i64,
        effect: TimeoutEffectState,
    },
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum TurnTimeoutError {
    #[cfg_attr(not(verus_keep_ghost), error("invalid turn timeout state"))]
    Invalid,
    #[cfg_attr(not(verus_keep_ghost), error("turn timeout authority changed"))]
    Conflict,
    #[cfg_attr(not(verus_keep_ghost), error("turn timeout deadline has not elapsed"))]
    NotDue,
}

/// The stored facts that decide a transition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutState {
    pub cause: TurnTimeoutCause,
    pub revision: u64,
    pub waiting_since_ms: i64,
    pub deadline_at_ms: i64,
    pub observed_at_ms: i64,
    pub disposition: TimeoutDisposition,
}

/// Start of the open approval waits and the deadline that they set.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApprovalWindow {
    pub since_ms: Option<i64>,
    pub deadline_ms: Option<i64>,
}

// ECMA-262 §21.1.2.6 defines Number.MAX_SAFE_INTEGER as 2^53 - 1.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_REVISION: u64 = 9_007_199_254_740_991;

impl TimeoutDisposition {
    // Rule — Only an Armed timeout can fire.
    #[cfg_attr(verus_keep_ghost, verus_spec(armed => ensures timeout_armed_rule(self, armed)))]
    pub fn is_armed(self) -> bool {
        matches!(self, Self::Armed)
    }

    // Rule — An Armed or Dormant timeout is still open.
    #[cfg_attr(verus_keep_ghost, verus_spec(open => ensures timeout_open_rule(self, open)))]
    pub fn is_open(self) -> bool {
        matches!(self, Self::Armed | Self::Dormant)
    }
}

// Rule — A terminal timeout blocks new work, and a superseded one does while approval operations are retained.
#[cfg_attr(verus_keep_ghost, verus_spec(blocked =>
    ensures timeout_dispatch_rule(disposition, operations, blocked),
))]
pub fn timeout_blocks_dispatch(disposition: TimeoutDisposition, operations: Option<usize>) -> bool {
    match disposition {
        TimeoutDisposition::Terminal { .. } => true,
        TimeoutDisposition::Superseded => match operations {
            Some(count) => count != 0,
            None => false,
        },
        TimeoutDisposition::Dormant | TimeoutDisposition::Armed => false,
    }
}

// Rule — The turn waits for an approval only while its timeout is open and an operation has an open wait.
#[cfg_attr(verus_keep_ghost, verus_spec(awaited =>
    ensures awaited_approval_rule(disposition, open_wait, awaited),
))]
pub fn approval_awaited(disposition: TimeoutDisposition, open_wait: Option<bool>) -> bool {
    disposition.is_open()
        && match open_wait {
            Some(open) => open,
            None => false,
        }
}

// Rule — A new timeout is Armed at revision 1 and was observed when its wait began.
#[cfg_attr(verus_keep_ghost, verus_spec(state =>
    ensures admitted_timeout_rule(cause, waiting_since_ms, deadline_at_ms, state),
))]
pub fn admitted_timeout(
    cause: TurnTimeoutCause,
    waiting_since_ms: i64,
    deadline_at_ms: i64,
) -> TimeoutState {
    TimeoutState {
        cause,
        revision: 1,
        waiting_since_ms,
        deadline_at_ms,
        observed_at_ms: waiting_since_ms,
        disposition: TimeoutDisposition::Armed,
    }
}

// Rule — A new approval budget is Dormant at revision 1, with every time set to its admission.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures admitted_approval_rule(now_ms, state)))]
pub fn admitted_approval(now_ms: i64) -> TimeoutState {
    TimeoutState {
        cause: TurnTimeoutCause::ApprovalBudget,
        revision: 1,
        waiting_since_ms: now_ms,
        deadline_at_ms: now_ms,
        observed_at_ms: now_ms,
        disposition: TimeoutDisposition::Dormant,
    }
}

// Rule — The retained approval waits agree with the cause, the stored wait and the stored deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures approval_window_rule(state, window, valid)))]
pub fn approval_window_matches(state: TimeoutState, window: ApprovalWindow) -> bool {
    match state.cause {
        TurnTimeoutCause::ServiceDeadline => false,
        TurnTimeoutCause::ApprovalBudget => {
            let same_start = match window.since_ms {
                Some(start) => start == state.waiting_since_ms,
                None => true,
            };
            let same_deadline = match window.deadline_ms {
                Some(deadline) => deadline == state.deadline_at_ms,
                None => true,
            };
            same_start
                && same_deadline
                && (!state.disposition.is_open()
                    || state.disposition.is_armed() == window.deadline_ms.is_some())
        }
        TurnTimeoutCause::ApprovalDenied
        | TurnTimeoutCause::ApprovalExpired
        | TurnTimeoutCause::ApprovalDisconnected => true,
    }
}

// Rule — A stored timeout has version 1, a UUID action, a safe revision, ordered times and an approval budget where its cause or state needs one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures timeout_state_rule(state, version, uuid_action, window, valid),
))]
pub fn timeout_state_valid(
    state: TimeoutState,
    version: u32,
    uuid_action: bool,
    window: Option<ApprovalWindow>,
) -> bool {
    let approval = match window {
        Some(window) => approval_window_matches(state, window),
        None => {
            matches!(state.cause, TurnTimeoutCause::ServiceDeadline)
                && !matches!(state.disposition, TimeoutDisposition::Dormant)
        }
    };
    let committed = match state.disposition {
        TimeoutDisposition::Terminal {
            committed_at_ms, ..
        } => committed_at_ms >= state.deadline_at_ms && committed_at_ms == state.observed_at_ms,
        _ => true,
    };
    approval
        && committed
        && version == 1
        && uuid_action
        && 1 <= state.revision
        && state.revision <= MAX_REVISION
        && 0 <= state.waiting_since_ms
        && state.waiting_since_ms <= state.deadline_at_ms
        && state.waiting_since_ms <= state.observed_at_ms
}

// Rule — Only the expected revision of an Armed timeout expires, not before its deadline, and the observed time never goes back.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures expired_timeout_rule(state, expected_revision, now_ms, next),
))]
pub fn expired_timeout(
    state: TimeoutState,
    expected_revision: u64,
    now_ms: i64,
) -> Result<TimeoutState, TurnTimeoutError> {
    if expected_revision != state.revision || !state.disposition.is_armed() {
        return Err(TurnTimeoutError::Conflict);
    }
    let now_ms = later(now_ms, state.observed_at_ms);
    if now_ms < state.deadline_at_ms {
        return Err(TurnTimeoutError::NotDue);
    }
    let Some(revision) = state.revision.checked_add(1) else {
        return Err(TurnTimeoutError::Invalid);
    };
    Ok(TimeoutState {
        cause: state.cause,
        revision,
        waiting_since_ms: state.waiting_since_ms,
        deadline_at_ms: state.deadline_at_ms,
        observed_at_ms: now_ms,
        disposition: TimeoutDisposition::Terminal {
            committed_at_ms: now_ms,
            effect: TimeoutEffectState::Unknown,
        },
    })
}

// Rule — Only the expected revision of an open timeout can be superseded, and nothing but its revision and disposition changes.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures superseded_timeout_rule(state, expected_revision, next),
))]
pub fn superseded_timeout(
    state: TimeoutState,
    expected_revision: u64,
) -> Result<TimeoutState, TurnTimeoutError> {
    if expected_revision != state.revision || !state.disposition.is_open() {
        return Err(TurnTimeoutError::Conflict);
    }
    let Some(revision) = state.revision.checked_add(1) else {
        return Err(TurnTimeoutError::Invalid);
    };
    Ok(TimeoutState {
        cause: state.cause,
        revision,
        waiting_since_ms: state.waiting_since_ms,
        deadline_at_ms: state.deadline_at_ms,
        observed_at_ms: state.observed_at_ms,
        disposition: TimeoutDisposition::Superseded,
    })
}

// Rule — Approval evidence reaches the retained budget only at the expected revision of an open approval timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(budget =>
    ensures approval_custody_rule(state, expected_revision, approval, budget),
))]
pub fn approval_for_change<Budget>(
    state: TimeoutState,
    expected_revision: u64,
    approval: Option<Budget>,
) -> Result<Budget, TurnTimeoutError> {
    if expected_revision != state.revision
        || !state.disposition.is_open()
        || !matches!(state.cause, TurnTimeoutCause::ApprovalBudget)
    {
        return Err(TurnTimeoutError::Conflict);
    }
    match approval {
        Some(budget) => Ok(budget),
        None => Err(TurnTimeoutError::Conflict),
    }
}

// Rule — An unchanged budget at an unchanged time keeps the state; any other change takes the next revision and the budget's wait and deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures approval_change_rule(state, same_budget, window, now_ms, next),
))]
pub fn state_after_approval_change(
    state: TimeoutState,
    same_budget: bool,
    window: ApprovalWindow,
    now_ms: i64,
) -> Result<TimeoutState, TurnTimeoutError> {
    let now_ms = later(now_ms, state.observed_at_ms);
    if same_budget && now_ms == state.observed_at_ms {
        return Ok(state);
    }
    let Some(revision) = state.revision.checked_add(1) else {
        return Err(TurnTimeoutError::Invalid);
    };
    let waiting_since_ms = match window.since_ms {
        Some(start) => start,
        None => state.waiting_since_ms,
    };
    let (deadline_at_ms, disposition) = match window.deadline_ms {
        Some(deadline) => (deadline, TimeoutDisposition::Armed),
        None => (state.deadline_at_ms, TimeoutDisposition::Dormant),
    };
    Ok(TimeoutState {
        cause: state.cause,
        revision,
        waiting_since_ms,
        deadline_at_ms,
        observed_at_ms: now_ms,
        disposition,
    })
}

// Rule — An approval leaves the state as it is; a refusal, expiry or lost wait arms its own cause at the observed time.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures approval_resolution_rule(state, resolution, next),
))]
pub fn state_after_resolution(state: TimeoutState, resolution: ApprovalResolution) -> TimeoutState {
    let cause = match resolution {
        ApprovalResolution::Approved => return state,
        ApprovalResolution::Denied => TurnTimeoutCause::ApprovalDenied,
        ApprovalResolution::Expired => TurnTimeoutCause::ApprovalExpired,
        ApprovalResolution::Disconnected => TurnTimeoutCause::ApprovalDisconnected,
    };
    TimeoutState {
        cause,
        revision: state.revision,
        waiting_since_ms: state.waiting_since_ms,
        deadline_at_ms: state.observed_at_ms,
        observed_at_ms: state.observed_at_ms,
        disposition: TimeoutDisposition::Armed,
    }
}

// Rule — Each cause has its own public failure class and explanation.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures timeout_failure_rule(cause, failure)))]
pub fn timeout_failure(cause: TurnTimeoutCause) -> (&'static str, &'static str) {
    match cause {
        TurnTimeoutCause::ServiceDeadline => (
            "agent_turn_timeout",
            "The server ended this turn because its time limit was reached. Earlier work may have completed. Review the conversation before sending a new message; this turn will not be replayed automatically.",
        ),
        TurnTimeoutCause::ApprovalBudget => (
            "approval_timeout",
            "The turn ended because its confirmed approval wait exceeded the allowed time. Earlier work may have completed. Execution cleanup is still required before continuing.",
        ),
        TurnTimeoutCause::ApprovalDenied => (
            "approval_denied",
            "The required approval was denied. This turn has ended and will not be replayed automatically.",
        ),
        TurnTimeoutCause::ApprovalExpired => (
            "approval_expired",
            "The required approval expired. This turn has ended and will not be replayed automatically.",
        ),
        TurnTimeoutCause::ApprovalDisconnected => (
            "approval_wait_disconnected",
            "The approval wait ended without a resumable operation. This turn has ended and will not be replayed automatically.",
        ),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "TurnTimeoutCause",
    rename = "TurnTimeoutCause",
    rename_all = "snake_case"
)]
enum TurnTimeoutCauseWire {
    ServiceDeadline,
    ApprovalBudget,
    ApprovalDenied,
    ApprovalExpired,
    ApprovalDisconnected,
}

impl Serialize for TurnTimeoutCause {
    // formal: no decision — Use the Serde-derived tags for the stored cause.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TurnTimeoutCauseWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for TurnTimeoutCause {
    // formal: no decision — Use the Serde-derived tags for the stored cause.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        TurnTimeoutCauseWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "TimeoutEffectState",
    rename = "TimeoutEffectState",
    rename_all = "snake_case"
)]
enum TimeoutEffectStateWire {
    Unknown,
    Dispatched,
    NotSent,
}

impl Serialize for TimeoutEffectState {
    // formal: no decision — Use the Serde-derived tags for the stored effect knowledge.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TimeoutEffectStateWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for TimeoutEffectState {
    // formal: no decision — Use the Serde-derived tags for the stored effect knowledge.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        TimeoutEffectStateWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "TimeoutDisposition",
    rename = "TimeoutDisposition",
    tag = "state",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum TimeoutDispositionWire {
    Dormant,
    Armed,
    Terminal {
        committed_at_ms: i64,
        effect: TimeoutEffectState,
    },
    Superseded,
}

impl Serialize for TimeoutDisposition {
    // formal: no decision — Use the Serde-derived tagged form of the stored disposition.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TimeoutDispositionWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for TimeoutDisposition {
    // formal: no decision — Use the Serde-derived tagged form of the stored disposition.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        TimeoutDispositionWire::deserialize(deserializer)
    }
}
