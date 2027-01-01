//! Decide the original control response bounds and guarded refusal routes.
use super::provider_endpoint_policy::ProviderMutationRoute;
use super::reply_policy::{hosted_failure_class, HostedFailureClass};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_http_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures control_body_length_rule(length, limit, allowed)))]
pub fn control_body_length_allowed(length: Option<u64>, limit: usize) -> bool {
    match length {
        Some(length) => length <= limit as u64,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures control_body_chunk_rule(held, incoming, limit, allowed)))]
pub fn control_body_chunk_allowed(held: usize, incoming: usize, limit: usize) -> bool {
    incoming <= limit.saturating_sub(held)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlStatus {
    Success,
    Unavailable,
    Rejected,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures control_http_status_rule(code, route)))]
pub fn control_http_status(code: u16) -> ControlStatus {
    match code {
        200..=299 => ControlStatus::Success,
        429 | 500..=599 => ControlStatus::Unavailable,
        _ => ControlStatus::Rejected,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures checkout_refusal_code_rule(route, code)))]
pub fn checkout_refusal_code(route: ProviderMutationRoute<'_>) -> Option<&'static str> {
    match route {
        ProviderMutationRoute::OpenComplete => Some("agent_worktree_checkout_retained"),
        ProviderMutationRoute::PurgeSlot(_) => Some("agent_purge_checkout_retained"),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutationFailureRoute {
    None,
    Checkout,
    ExactConflict,
    Classified(HostedFailureClass),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures mutation_http_failure_rule(status, tag, code, detail, retryable, install_skill, checkout, route)))]
pub fn mutation_http_failure(
    status: u16,
    tag: &str,
    code: &str,
    detail: &str,
    retryable: bool,
    install_skill: bool,
    checkout: Option<&str>,
) -> MutationFailureRoute {
    use MutationFailureRoute::*;
    if !mutation_failure_status_allowed(status) || tag != "failure" || retryable != (status == 503)
    {
        return None;
    }
    let checkout_matches = match checkout {
        Some(expected) => expected == code,
        Option::None => false,
    };
    if !retryable && checkout_matches && !detail.is_empty() {
        return Checkout;
    }
    if !retryable
        && (code == "runtime_mutation_replay_mismatch" || code == "mutation_authority_conflict")
    {
        return ExactConflict;
    }
    match hosted_failure_class(code, detail, retryable, install_skill) {
        class @ (HostedFailureClass::LedgerHold
        | HostedFailureClass::SkillModified
        | HostedFailureClass::SkillPreviousUnavailable
        | HostedFailureClass::SkillRetentionFull
        | HostedFailureClass::SkillRecoveryConflict
        | HostedFailureClass::SkillPreparationExhausted
        | HostedFailureClass::Capacity
        | HostedFailureClass::IdentityConflict) => Classified(class),
        HostedFailureClass::Unavailable if !code.is_empty() => {
            Classified(HostedFailureClass::Unavailable)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures workspace_discard_rule(expected, observed, matches)))]
pub fn workspace_discard_matches(
    expected: (&str, &str, &str, u64),
    observed: (&str, &str, &str, u64),
) -> bool {
    expected.0 == observed.0
        && expected.1 == observed.1
        && expected.2 == observed.2
        && expected.3 == observed.3
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures mutation_failure_status_rule(status, allowed)))]
pub fn mutation_failure_status_allowed(status: u16) -> bool {
    matches!(status, 400 | 503)
}
