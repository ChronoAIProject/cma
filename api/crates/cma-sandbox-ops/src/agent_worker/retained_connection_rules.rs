#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_connection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryPlacement<'a> {
    pub agent: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryReceiver<'a> {
    pub agent: &'a str,
    pub member: &'a str,
    pub protocol: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedParkRetirement {
    Continue,
    Confirm,
    KeepPending,
}

// Rule — CLAUDE.md §5, The database is the only authority. Recovery discovery must come
// from the current routed scope and the observed Agent's own Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_candidate_rule(in_scope, observed_sandbox, routed_sandbox, eligible, result)))]
pub fn retained_recovery_candidate_allowed(
    in_scope: bool,
    observed_sandbox: &str,
    routed_sandbox: &str,
    eligible: bool,
) -> bool {
    in_scope && observed_sandbox == routed_sandbox && eligible
}

// Rule — CLAUDE.md §5, The database is the only authority. Only the exact routed
// Agent placement and the scope's receiving member and protocol can attach.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receiver_rule(placement, sandbox, token, expected, result)))]
pub fn retained_recovery_receiver_matches(
    placement: Option<RecoveryPlacement<'_>>,
    sandbox: &str,
    token: RecoveryReceiver<'_>,
    expected: RecoveryReceiver<'_>,
) -> bool {
    let Some(placement) = placement else {
        return false;
    };
    placement.agent == expected.agent
        && placement.sandbox == sandbox
        && token.agent == expected.agent
        && token.member == expected.member
        && token.protocol == expected.protocol
}

// Rule — CLAUDE.md §5, The database is the only authority. A consumed park needs
// durable confirmation by a current owner before the attachment reports success.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_park_retirement_rule(consumed, current, result)))]
pub fn retained_park_retirement_plan(consumed: bool, current: bool) -> RetainedParkRetirement {
    if !consumed {
        RetainedParkRetirement::Continue
    } else if current {
        RetainedParkRetirement::Confirm
    } else {
        RetainedParkRetirement::KeepPending
    }
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. A parked Agent
// stays parked except for the same retained target with a locally held retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_park_wait_rule(attached, pending, result)))]
pub fn retained_park_still_blocks(attached: bool, pending: bool) -> bool {
    !(attached && pending)
}
