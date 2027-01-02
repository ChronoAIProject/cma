//! Turn control decisions after admission, including recovery of a guarded Cancel.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimWindow {
    Expired,
    QueueDeadline,
    LeaseDeadline,
}

// Rule — Compare both clock samples to the original deadline. Equality spends the window.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    ensures turn_claim_window_result(now, lease_end, deadline, window),
))]
pub fn turn_claim_window(
    now: Option<u64>,
    lease_end: Option<u64>,
    deadline: Option<u64>,
) -> ClaimWindow {
    if let Some(limit) = deadline {
        if let Some(start) = now {
            if start >= limit {
                return ClaimWindow::Expired;
            }
        }
        if let Some(end) = lease_end {
            if end >= limit {
                return ClaimWindow::QueueDeadline;
            }
        }
    }
    ClaimWindow::LeaseDeadline
}

/// Provenance recorded on the control. The command and response have separate IDs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlBinding<'a> {
    pub command: &'a str,
    pub response_command: &'a str,
    pub response: &'a str,
    pub turn: u64,
}

/// The control's envelope and its optional dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlRecord<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub response: Option<&'a str>,
    pub target: Option<u64>,
    pub dispatched_turn: Option<u64>,
}

/// The original message as read from the command ledger.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SourceRecord<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub response: Option<&'a str>,
    pub message: bool,
    pub dispatched_turn: Option<u64>,
}

// Rule — Only a control attached to its own source message can replay, even after completion.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_binding_result(binding, control, source, valid),
))]
pub fn turn_binding_matches(
    binding: ControlBinding<'_>,
    control: ControlRecord<'_>,
    source: SourceRecord<'_>,
) -> bool {
    if binding.command != control.command
        || binding.response_command.is_empty()
        || binding.response_command == control.command
        || control.response.is_some()
        || control.target != Some(binding.turn)
        || (control.dispatched_turn.is_some() && control.dispatched_turn != control.target)
    {
        return false;
    }
    source.message
        && source.command == binding.response_command
        && source.agent == control.agent
        && source.response == Some(binding.response)
        && source.dispatched_turn == control.target
}
