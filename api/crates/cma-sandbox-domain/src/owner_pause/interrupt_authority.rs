//! Immutable credit reservation and live execution qualifications.

use cma_types::{
    resource_access::{ResourceActor, ResourceOwner},
    SubjectId,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interrupt_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditInterruptMarker<T> {
    Ordinary,
    Credit(T),
    Corrupt,
}

// Rule — An orphan dispatch marker or an invalid cancellation record cannot use ordinary authority.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures credit_interrupt_marker_rule(marker, dispatch, route)))]
pub fn credit_interrupt_marker<T>(
    marker: Result<Option<T>, ()>, dispatch: bool,
) -> CreditInterruptMarker<T> {
    match marker {
        Ok(Some(original)) => CreditInterruptMarker::Credit(original),
        Ok(None) if !dispatch => CreditInterruptMarker::Ordinary,
        Ok(None) | Err(()) => CreditInterruptMarker::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditInterruptIdentity<'a> {
    pub source_reference: &'a str,
    pub command: &'a str,
    pub authority: &'a str,
    pub correlation: &'a str,
    pub key_digest: &'a str,
    pub policy: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditInterruptFacts<'a> {
    pub valid_episode: bool,
    pub interrupt: bool,
    pub owner: &'a ResourceOwner,
    pub payer: &'a SubjectId,
    pub actor: &'a ResourceActor,
    pub internal_subject: &'a str,
    pub api_source: bool,
    pub has_grant: bool,
    pub has_replay_principal: bool,
}

// Rule — Match the stored identities, personal payer, undelegated internal actor and both dispatches.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires match (saved_dispatch, work_dispatch) {
        (Some(saved), Some(work)) => dispatch_equal.requires((saved, work)),
        _ => true,
    },
    ensures credit_interrupt_identity_rule(expected, actual, facts, saved_dispatch, work_dispatch, dispatch_equal, accepted),
))]
pub fn credit_interrupt_identity_matches<'a, D, F: FnOnce(&'a D, &'a D) -> bool>(
    expected: CreditInterruptIdentity<'_>,
    actual: CreditInterruptIdentity<'_>,
    facts: CreditInterruptFacts<'_>,
    saved_dispatch: Option<&'a D>,
    work_dispatch: Option<&'a D>,
    dispatch_equal: F,
) -> bool {
    let policy = if expected.policy == 0 { 1 } else { expected.policy };
    facts.valid_episode
        && facts.interrupt
        && matches!(facts.owner, ResourceOwner::Person { subject } if subject == facts.payer)
        && matches!(facts.actor, ResourceActor::Api { subject, delegation_id }
            if subject.as_str() == facts.internal_subject && delegation_id.is_none())
        && facts.api_source
        && !facts.has_grant
        && !facts.has_replay_principal
        && match (saved_dispatch, work_dispatch) {
            (Some(saved), Some(work)) => dispatch_equal(saved, work),
            (None, None) => true,
            _ => false,
        }
        && actual.source_reference == expected.source_reference
        && actual.command == expected.command
        && actual.authority == expected.authority
        && actual.correlation == expected.correlation
        && actual.key_digest == expected.key_digest
        && actual.policy == policy
}

// Rule — Require the original receipt and queue deadline and a nonterminal stored attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires receipt_equal.requires((original, candidate)),
    ensures credit_interrupt_candidate_rule(original, candidate, original_deadline, candidate_deadline, terminal, receipt_equal, accepted),
))]
pub fn credit_interrupt_candidate_matches<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    original: &'a R,
    candidate: &'a R,
    original_deadline: &str,
    candidate_deadline: &str,
    terminal: bool,
    receipt_equal: F,
) -> bool {
    receipt_equal(original, candidate) && original_deadline == candidate_deadline && !terminal
}

// Rule — Actually live custody and the same personal policy are all required before using a reserved Interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_interrupt_live_custody_rule(sandbox, agent, policy, expected_policy, personal, accepted)))]
pub fn credit_interrupt_live_custody(
    sandbox: bool, agent: bool, policy: u64, expected_policy: u64, personal: Option<bool>,
) -> bool {
    sandbox && agent && policy == expected_policy && !matches!(personal, Some(false))
}

// Rule — A reserved Interrupt can control only the original nonterminal source dispatch generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_interrupt_live_source_rule(terminal, dispatch_generation, expected_generation, accepted)))]
pub fn credit_interrupt_live_source_matches(
    terminal: bool, dispatch_generation: Option<u64>, expected_generation: u64,
) -> bool {
    !terminal && dispatch_generation == Some(expected_generation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditInterruptLookupFailure {
    StaleClaim,
    Conflict,
    NotFound,
    Corrupt,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditInterruptLookupError {
    Conflict,
    NotFound,
    Corrupt,
    Unavailable,
}

// Rule — Preserve the meaning of an error from the committed Interrupt lookup without returning an absent reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures credit_interrupt_lookup_error_rule(failure, error)))]
pub fn credit_interrupt_lookup_error(failure: CreditInterruptLookupFailure) -> CreditInterruptLookupError {
    match failure {
        CreditInterruptLookupFailure::StaleClaim | CreditInterruptLookupFailure::Conflict => CreditInterruptLookupError::Conflict,
        CreditInterruptLookupFailure::NotFound => CreditInterruptLookupError::NotFound,
        CreditInterruptLookupFailure::Corrupt => CreditInterruptLookupError::Corrupt,
        CreditInterruptLookupFailure::Other => CreditInterruptLookupError::Unavailable,
    }
}
