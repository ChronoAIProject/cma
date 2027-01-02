//! Validate the retained turn-timeout identity, approval window and envelope.

#[cfg(verus_keep_ghost)]
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};
#[cfg(verus_keep_ghost)]
include!("turn_timeout_validation_rules_spec.rs");

// Rule — An identifier has at least one UTF-8 byte, fits its limit and contains no Unicode control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures timeout_identifier_rule(value, limit, valid)
))]
pub fn timeout_identifier(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.as_bytes().len() <= limit
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool =>
                ensures control == timeout_control_scalar(scalar),
            ))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
        )
}

// Rule — A digest or boot is exactly the required number of ASCII hex bytes, in either case.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures timeout_hex_rule(value, width, valid)
))]
pub fn timeout_hex(value: &str, width: usize) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != width {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes@ == value.spec_bytes(), bytes.len() == width,
            timeout_hex_prefix(bytes@, index as int),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if !bytes[index].is_ascii_hexdigit() {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedTurnBinding<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub boot: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
    pub turn: u64,
    pub operation: u64,
    pub prompt: &'a str,
}

// Rule — Bind the original well-formed execution coordinates and match the prompt derived from their exact conversation, generation and turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_turn_binding_rule(binding, prompt, valid)
))]
pub fn retained_turn_binding_valid(binding: &RetainedTurnBinding<'_>, prompt: &str) -> bool {
    timeout_identifier(binding.agent, 256)
        && timeout_identifier(binding.command, 256)
        && timeout_identifier(binding.creation_key, 256)
        && timeout_hex(binding.creation_fingerprint, 64)
        && timeout_hex(binding.boot, 32)
        && timeout_identifier(binding.conversation, 1024)
        && binding.generation != 0
        && binding.turn != 0
        && binding.operation != 0
        && binding.prompt == prompt
}

// Rule — The retained identity is the same incarnation only for the original Agent ID, creation key and creation fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures turn_incarnation_rule(retained, current, same)
))]
pub fn turn_incarnation_matches(retained: (&str, &str, &str), current: (&str, &str, &str)) -> bool {
    retained.0 == current.0 && retained.1 == current.1 && retained.2 == current.2
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetainedTimeoutDisposition {
    Dormant,
    Armed,
    Terminal { committed_at_ms: i64 },
    Superseded,
}

// Rule — Only Armed allows expiry to be attempted.
#[cfg_attr(verus_keep_ghost, verus_spec(armed =>
    ensures retained_timeout_armed_rule(disposition, armed)
))]
pub fn retained_timeout_armed(disposition: RetainedTimeoutDisposition) -> bool {
    matches!(disposition, RetainedTimeoutDisposition::Armed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetainedTimeoutCause {
    ServiceDeadline,
    ApprovalBudget,
    ApprovalDenied,
    ApprovalExpired,
    ApprovalDisconnected,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ApprovalWindowCheck {
    Invalid,
    Read,
    Skip,
}

// Rule — A ServiceDeadline cannot have an approval budget. An ApprovalBudget policy with a validated budget must read its window.
#[cfg_attr(verus_keep_ghost, verus_spec(check =>
    ensures retained_approval_window_check_rule(cause, budget_present, check)
))]
pub fn retained_approval_window_check(
    cause: RetainedTimeoutCause,
    budget_present: bool,
) -> ApprovalWindowCheck {
    match (cause, budget_present) {
        (RetainedTimeoutCause::ServiceDeadline, true) => ApprovalWindowCheck::Invalid,
        (RetainedTimeoutCause::ApprovalBudget, true) => ApprovalWindowCheck::Read,
        _ => ApprovalWindowCheck::Skip,
    }
}

// Rule — Present budget coordinates must equal the retained window. An open timeout is armed exactly when the budget has a deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_approval_window_matches_rule(retained, actual, open, armed, valid)
))]
pub fn retained_approval_window_matches(
    retained: (i64, i64),
    actual: (Option<i64>, Option<i64>),
    open: bool,
    armed: bool,
) -> bool {
    (actual.0.is_none() || actual.0 == Some(retained.0))
        && (actual.1.is_none() || actual.1 == Some(retained.1))
        && (!open || armed == actual.1.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedTimeoutEnvelope {
    pub version: u32,
    pub uuid_valid: bool,
    pub revision: u64,
    pub waiting_since_ms: i64,
    pub deadline_at_ms: i64,
    pub observed_at_ms: i64,
    pub cause: RetainedTimeoutCause,
    pub budget_present: bool,
    pub disposition: RetainedTimeoutDisposition,
}

// Rule — A retained timeout has the version, action identity, revision and ordered clocks of its original disposition and approval custody.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_timeout_envelope_rule(facts, valid)
))]
pub fn retained_timeout_envelope_valid(facts: &RetainedTimeoutEnvelope) -> bool {
    if facts.version != 1
        || !facts.uuid_valid
        || facts.revision == 0
        || facts.revision > 9_007_199_254_740_991
        || facts.waiting_since_ms < 0
        || facts.deadline_at_ms < facts.waiting_since_ms
        || facts.observed_at_ms < facts.waiting_since_ms
        || (!matches!(facts.cause, RetainedTimeoutCause::ServiceDeadline) && !facts.budget_present)
        || (!facts.budget_present
            && matches!(facts.disposition, RetainedTimeoutDisposition::Dormant))
    {
        return false;
    }
    !matches!(facts.disposition, RetainedTimeoutDisposition::Terminal { committed_at_ms }
        if committed_at_ms < facts.deadline_at_ms || committed_at_ms != facts.observed_at_ms)
}

#[path = "turn_approval_validation_rules.rs"]
mod approval_validation;
pub use approval_validation::*;

#[path = "turn_approval_time_rules.rs"]
mod approval_time;
pub use approval_time::*;
