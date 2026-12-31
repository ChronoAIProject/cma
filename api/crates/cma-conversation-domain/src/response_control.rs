//! Which controls a reader sees for a response.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("response_control_spec.rs");

/// The most commands on one review page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_REVIEW_ROWS: usize = 4;

/// A command that may control a running turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Interrupt,
    Steer,
    Approval,
    Message,
}

/// The conditions of the control that sends a queued message now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendNowState {
    /// The runtime can interrupt a turn.
    pub cancel: bool,
    /// The reader's own session allows the control.
    pub own_session: bool,
    /// The Agent runs a turn that nobody has asked to stop.
    pub interruptible: bool,
    /// The store keeps queued interrupts.
    pub stored: bool,
    /// The service admits work without model credit.
    pub unfunded: bool,
    /// The reader may operate the Agent and interact with it.
    pub permitted: bool,
}

// Rule — A runtime takes an interrupt, a steering message or an approval answer when it supports that control. A plain message is no control.
#[cfg_attr(verus_keep_ghost, verus_spec(supported =>
    ensures supported_control_rule(kind, interrupt, steer, approval, supported),
))]
pub fn supports_control(kind: ControlKind, interrupt: bool, steer: bool, approval: bool) -> bool {
    match kind {
        ControlKind::Interrupt => interrupt,
        ControlKind::Steer => steer,
        ControlKind::Approval => approval,
        ControlKind::Message => false,
    }
}

// Rule — A control has a target while the response is open and its own turn is the active one.
#[cfg_attr(verus_keep_ghost, verus_spec(is_active =>
    ensures control_target_rule(ended, turn, active, is_active),
))]
pub fn control_target_is_active(ended: bool, turn: Option<u64>, active: Option<u64>) -> bool {
    match (turn, active) {
        (Some(turn), Some(active)) => !ended && turn == active,
        _ => false,
    }
}

// Rule — A reader sees the control that sends a queued message now only with an active target and when every other condition holds.
#[cfg_attr(verus_keep_ghost, verus_spec(shown =>
    ensures send_now_rule(target_active, state, shown),
))]
pub fn shows_send_now(target_active: bool, state: SendNowState) -> bool {
    target_active
        && state.cancel
        && state.own_session
        && state.interruptible
        && state.stored
        && state.unfunded
        && state.permitted
}

// Rule — A review page has 1 to 4 rows and starts after a signed position.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures review_page_rule(rows, after, valid),
))]
pub fn valid_review_page(rows: usize, after: u64) -> bool {
    (1..=MAX_REVIEW_ROWS).contains(&rows) && after <= i64::MAX as u64
}

// Rule — A command waits for review when it was dispatched, has not ended and belongs to the reader and the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(waits =>
    ensures review_row_rule(same_scope, ended, dispatched, waits),
))]
pub fn waits_for_review(same_scope: bool, ended: bool, dispatched: bool) -> bool {
    same_scope && !ended && dispatched
}
