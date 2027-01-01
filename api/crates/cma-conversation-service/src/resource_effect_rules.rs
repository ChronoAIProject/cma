//! Decisions made while reconciling retained effect evidence.

use crate::effect_intent_identity::{same_effect_intent, EffectIntent};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("resource_effect_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderOutcome {
    Prepared,
    SubmissionUnknown,
    Submitted,
    CommitConfirmed,
    Rejected,
    ReconciliationRequired,
}

// Rule — Only a confirmed commit or a rejection is a retained terminal observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_effect_terminal_rule(outcome, result)))]
pub fn retained_effect_terminal(outcome: ProviderOutcome) -> bool {
    matches!(outcome, ProviderOutcome::CommitConfirmed | ProviderOutcome::Rejected)
}

// Rule — A captured ledger page must contain a row and must fit the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_page_size_rule(limit, count, result)))]
pub fn effect_page_size(limit: u32, count: usize) -> bool {
    count > 0 && count <= limit as usize
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EffectCapture<Ticket> {
    EvidenceMismatch,
    ObservePermit,
    Use(Ticket),
}

// Rule — A matching registration can read only its retained execution permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_ledger_capture_rule(wanted, actual, permit, result)))]
pub fn effect_ledger_capture<Ticket>(
    wanted: &str,
    actual: &str,
    permit: Option<Option<Ticket>>,
) -> EffectCapture<Ticket> {
    if wanted != actual {
        return EffectCapture::EvidenceMismatch;
    }
    match permit {
        None => EffectCapture::ObservePermit,
        Some(None) => EffectCapture::EvidenceMismatch,
        Some(Some(ticket)) => EffectCapture::Use(ticket),
    }
}

// Rule — Each ledger row is next in sequence and has an ID absent from the complete accepted prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures effect_ledger_step_rule(after, ordinal, seen@, id, admitted)))]
pub fn effect_ledger_step(after: u32, ordinal: u64, seen: &[String], id: &str) -> bool {
    if !effect_ledger_position(after, ordinal) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= seen.len(),
            effect_ledger_position_rule(after, ordinal, true),
            forall |i: int| 0 <= i < index ==> (#[trigger] seen@[i])@ != id@,
        decreases seen.len() - index,
    ))]
    while index < seen.len() {
        if seen[index].as_str() == id {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The current ledger record must be the next numbered row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_ledger_position_rule(after, ordinal, result)))]
pub fn effect_ledger_position(after: u32, ordinal: u64) -> bool {
    ordinal == u64::from(after) + 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EffectObservationPlan {
    EvidenceMismatch,
    Duplicate,
    Capacity,
    Append { terminal: bool },
}

// Rule — Verify intent and provider status before duplicate detection and the reserved terminal slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_observation_plan_rule(
    expected, observed, status, current_digest, retained, observations, limit, result,
)))]
pub fn effect_observation_plan(
    expected: EffectIntent<'_>,
    observed: EffectIntent<'_>,
    status: ProviderOutcome,
    current_digest: &str,
    retained: Option<(ProviderOutcome, &str)>,
    observations: usize,
    limit: usize,
) -> EffectObservationPlan {
    if !same_effect_intent(expected, observed)
        || matches!(status, ProviderOutcome::Prepared | ProviderOutcome::SubmissionUnknown)
    {
        return EffectObservationPlan::EvidenceMismatch;
    }
    let duplicate = match (retained, status) {
        (Some((ProviderOutcome::Submitted, digest)), ProviderOutcome::Submitted)
        | (Some((ProviderOutcome::CommitConfirmed, digest)), ProviderOutcome::CommitConfirmed)
        | (Some((ProviderOutcome::Rejected, digest)), ProviderOutcome::Rejected)
        | (Some((ProviderOutcome::ReconciliationRequired, digest)), ProviderOutcome::ReconciliationRequired) => digest == current_digest,
        _ => false,
    };
    if duplicate {
        return EffectObservationPlan::Duplicate;
    }
    let terminal = retained_effect_terminal(status);
    if !terminal && (limit == 0 || observations >= limit - 1) {
        EffectObservationPlan::Capacity
    } else {
        EffectObservationPlan::Append { terminal }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EffectCompletion<Error> {
    Terminal,
    Unresolved,
    Failed(Error),
}

// Rule — Preserve the exact error for a failed effect. Count only a successful terminal observation as terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_completion_rule(observed, result)))]
pub fn effect_completion<E>(observed: Result<bool, E>) -> EffectCompletion<E> {
    match observed {
        Ok(true) => EffectCompletion::Terminal,
        Ok(false) => EffectCompletion::Unresolved,
        Err(error) => EffectCompletion::Failed(error),
    }
}
