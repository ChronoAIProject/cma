//! Classify a completed effect attempt from its observed evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outcome_spec.rs");

/// Evidence supplied by the operation's caller after its effect attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    Stale,
    Discard { confirmed: bool },
    Receipt { valid: bool },
    Unavailable,
}

/// The caller's disposition for this effect attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Stale,
    Discarded,
    Complete,
    InvalidReceipt,
    Unavailable,
}

// Rule — Only confirmed discard and valid receipt evidence settle the attempt. Preserve stale authority and invalid receipt as distinct results.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outcome_result(evidence, result)))]
pub fn classify(evidence: Evidence) -> Outcome {
    match evidence {
        Evidence::Stale => Outcome::Stale,
        Evidence::Discard { confirmed: true } => Outcome::Discarded,
        Evidence::Receipt { valid: true } => Outcome::Complete,
        Evidence::Receipt { valid: false } => Outcome::InvalidReceipt,
        Evidence::Unavailable | Evidence::Discard { confirmed: false } => Outcome::Unavailable,
    }
}

/// The successful response to apply to the Workspace after validation.
// Rule — Construction receives the original successful reply only after acceptance. Adapter errors retain their original payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures construction_input_result(outcome, reply, result)))]
pub fn construction_input<R, E>(outcome: Outcome, reply: Result<R, E>) -> Result<Option<R>, E> {
    match (outcome, reply) {
        (Outcome::Complete, Ok(reply)) => Ok(Some(reply)),
        (_, Ok(_)) => Ok(None),
        (_, Err(error)) => Err(error),
    }
}

/// The publication or retry selected after attempting to construct the Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Publication<W, E> {
    Conflict,
    Discard(E),
    Ready(W),
    RetryInvalidReceipt,
    RetryUnavailable(E),
}

// Rule — A stale fence conflicts. Only a confirmed discard or an accepted, constructed Workspace can publish. Refusals retain the original adapter error or require an invalid-receipt retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_result(outcome, constructed, result)))]
pub fn initialization_publication<W, E>(
    outcome: Outcome,
    constructed: Result<Option<W>, E>,
) -> Publication<W, E> {
    match (outcome, constructed) {
        (Outcome::Stale, _) => Publication::Conflict,
        (Outcome::Discarded, Err(error)) => Publication::Discard(error),
        (Outcome::Complete, Ok(Some(workspace))) => Publication::Ready(workspace),
        (_, Err(error)) => Publication::RetryUnavailable(error),
        (_, Ok(_)) => Publication::RetryInvalidReceipt,
    }
}

/// The durable result of attempting an Agent Ready write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStartupPublication {
    Committed,
    Replayed,
    KnownAborted,
    Unresolved,
    StaleFence,
    Superseded,
}

/// Effects or refusals after an Agent Ready write has been observed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupReadyAction {
    ActivateThenNotify,
    Activate,
    ReportAborted,
    ReportUnresolved,
    StaleFence,
    Superseded,
}

/// Rule — A committed Ready activates before notifying. Replay only activates. Refusals retain their exact outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_action_result(receipt, result)))]
pub fn startup_ready_action(receipt: AgentStartupPublication) -> StartupReadyAction {
    match receipt {
        AgentStartupPublication::Committed => StartupReadyAction::ActivateThenNotify,
        AgentStartupPublication::Replayed => StartupReadyAction::Activate,
        AgentStartupPublication::KnownAborted => StartupReadyAction::ReportAborted,
        AgentStartupPublication::Unresolved => StartupReadyAction::ReportUnresolved,
        AgentStartupPublication::StaleFence => StartupReadyAction::StaleFence,
        AgentStartupPublication::Superseded => StartupReadyAction::Superseded,
    }
}
