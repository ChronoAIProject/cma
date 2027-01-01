//! Decide the steps of one accepted recovery attempt.
use crate::agent_capacity_recovery::{
    commit_result::RecoveryCommit,
    receipt_read::{recovery_receipt_request_matches, ReceiptRequest},
    result_rules::ResultPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What follows one restricted attach.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachStep<T, E> {
    Confirm(T),
    Retry,
    Fail(E),
}

/// What follows the stored outcome of one completion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionStep {
    Reconcile,
    Activate,
    Report,
    Refuse,
}

/// The attachment that may be acknowledged under one activation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationAnswer<T> {
    Current(T),
    Changed,
}

// Rule — A claim must hold the whole original request and its own Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_request_rule(claimed, agent, requested, result)))]
pub fn claim_matches(
    claimed: ReceiptRequest<'_>,
    agent: &str,
    requested: ReceiptRequest<'_>,
) -> bool {
    recovery_receipt_request_matches(claimed, requested) && agent == requested.identity.agent
}

// Rule — Only completed work is attached again; waiting and superseded work is reported unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reattach_rule(phase, result)))]
pub fn attaches_again(phase: ResultPhase) -> bool {
    matches!(phase, ResultPhase::Completed)
}

// Rule — An attachment counts only while the activation is still the one that was read before it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires same.requires((before, after)),
        forall |yes: bool| !(#[trigger] same.ensures((before, after), yes) && same.ensures((before, after), !yes)),
    ensures activation_answer_rule(before, after, same, attached, result),
))]
pub fn activation_answer<A, T, F: FnOnce(&A, &A) -> bool>(
    before: &A,
    after: &A,
    attached: T,
    same: F,
) -> ActivationAnswer<T> {
    if same(before, after) {
        ActivationAnswer::Current(attached)
    } else {
        ActivationAnswer::Changed
    }
}

// Rule — A timeout or an unavailable runtime is tried again later; every other failure ends the attempt unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |error: &E| #[trigger] unavailable.requires((error,)),
        forall |error: &E, yes: bool| !(#[trigger] unavailable.ensures((error,), yes) && unavailable.ensures((error,), !yes)),
    ensures attach_step_rule(answer, unavailable, result),
))]
pub fn attach_step<T, E, F: FnOnce(&E) -> bool>(
    answer: Option<Result<T, E>>,
    unavailable: F,
) -> AttachStep<T, E> {
    match answer {
        None => AttachStep::Retry,
        Some(Ok(attached)) => AttachStep::Confirm(attached),
        Some(Err(error)) => {
            if unavailable(&error) {
                AttachStep::Retry
            } else {
                AttachStep::Fail(error)
            }
        }
    }
}

// Rule — Completion writes the revision directly after the claimed one; the last revision has none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_revision_rule(claimed, result)))]
pub fn completed_revision(claimed: u64) -> Option<u64> {
    claimed.checked_add(1)
}

// Rule — Reconcile an unknown completion once, and activate only a recorded result that equals the expected work.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |recorded: &W| #[trigger] same.requires((recorded, expected)),
        forall |recorded: &W, yes: bool| !(#[trigger] same.ensures((recorded, expected), yes) && same.ensures((recorded, expected), !yes)),
    ensures completion_step_rule(outcome, reconciled, expected, same, result),
))]
pub fn completion_step<W, F: FnOnce(&W, &W) -> bool>(
    outcome: RecoveryCommit<&W>,
    reconciled: bool,
    expected: &W,
    same: F,
) -> CompletionStep {
    match outcome {
        RecoveryCommit::Unknown if !reconciled => CompletionStep::Reconcile,
        RecoveryCommit::Unknown | RecoveryCommit::KnownAbort => CompletionStep::Report,
        RecoveryCommit::Recorded(recorded) => {
            if same(recorded, expected) {
                CompletionStep::Activate
            } else {
                CompletionStep::Refuse
            }
        }
    }
}
