//! The pre-decode probe and the action for inspected custody.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_spec.rs");

/// Facts available before decoding a stored operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presence {
    pub operation_present: bool,
    pub first_claim: bool,
    /// Absence of a binding, or whether an existing binding matches.
    pub binding_matches: Option<bool>,
}

/// The next step before inspecting operation custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    Start,
    Decode,
    Decline,
}

/// Facts about a decoded incumbent relevant to custody selection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Incumbent {
    pub expected_kind: bool,
    pub lease_until_ms: i64,
    pub same_holder: bool,
}

/// What to do with a lease that is still live at the supplied time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivePolicy {
    Decline,
    ResumeSame,
}

/// The single action to attempt on the incumbent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Resume,
    Reacquire,
    Transfer,
    Decline,
}

/// A first claim may start on absence. A mismatched binding precludes decoding.
/// Rule — Start requires missing custody and binding on a first claim; decode requires present custody and no mismatched binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures probe_result(presence, result)))]
pub fn probe(presence: Presence) -> Probe {
    if presence.operation_present {
        if matches!(presence.binding_matches, Some(false)) {
            Probe::Decline
        } else {
            Probe::Decode
        }
    } else if presence.first_claim && presence.binding_matches.is_none() {
        Probe::Start
    } else {
        Probe::Decline
    }
}

/// Select by kind, expiry and holder. Equality with expiry permits a new claim.
/// Rule — Select exactly one action: expected kind, live policy, expiry and holder determine the result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures select_result(incumbent, now_ms, live_policy, result)))]
pub fn select(incumbent: Incumbent, now_ms: i64, live_policy: LivePolicy) -> Action {
    if !incumbent.expected_kind {
        return Action::Decline;
    }

    if now_ms < incumbent.lease_until_ms {
        if incumbent.same_holder && matches!(live_policy, LivePolicy::ResumeSame) {
            Action::Resume
        } else {
            Action::Decline
        }
    } else if incumbent.same_holder {
        Action::Reacquire
    } else {
        Action::Transfer
    }
}
