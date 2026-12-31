#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(super) struct ChoiceIdentity<'a> {
    pub(super) runtime: &'a str,
    pub(super) provision_generation: i64,
    pub(super) conversation: &'a str,
    pub(super) boot: &'a str,
    pub(super) operation: &'a str,
    pub(super) fence: i64,
    pub(super) generation: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(super) enum ObservationOutcome {
    NotAttempted,
    Applied,
    ModelAndEffortRefused,
    EffortRefused,
}

/// A later positive application supersedes an earlier attach result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_observation(outcome, attempted_at, applied_at, writer_published, result)))]
pub(super) fn records_attempt(
    outcome: ObservationOutcome,
    attempted_at: u64,
    applied_at: Option<u64>,
    writer_published: bool,
) -> bool {
    if let Some(applied_at) = applied_at {
        if applied_at > attempted_at {
            return false;
        }
    }
    match outcome {
        ObservationOutcome::NotAttempted => false,
        ObservationOutcome::Applied => writer_published,
        ObservationOutcome::ModelAndEffortRefused | ObservationOutcome::EffortRefused => true,
    }
}

/// Record the exact acknowledged outcome; absent attempts do not replace a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_tag(outcome, has_choices, result)))]
pub(super) fn receipt_tag(outcome: ObservationOutcome, has_choices: bool) -> Option<&'static str> {
    if !has_choices {
        return None;
    }
    match outcome {
        ObservationOutcome::NotAttempted => None,
        ObservationOutcome::Applied => Some("applied"),
        ObservationOutcome::ModelAndEffortRefused => Some("model_and_effort"),
        ObservationOutcome::EffortRefused => Some("effort"),
    }
}

/// A saved result belongs only to the exact attached conversation and choices.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_identity(saved, attached, stored_choices, current_choices, agent_generation, result)))]
pub(super) fn matches_observation(
    saved: ChoiceIdentity<'_>,
    attached: ChoiceIdentity<'_>,
    stored_choices: (&str, &str),
    current_choices: (&str, &str),
    agent_generation: u64,
) -> bool {
    saved.runtime == attached.runtime
        && saved.provision_generation == attached.provision_generation
        && saved.conversation == attached.conversation
        && saved.boot == attached.boot
        && saved.operation == attached.operation
        && saved.fence == attached.fence
        && saved.generation == attached.generation
        && saved.generation >= 0
        && saved.generation as u64 == agent_generation
        && stored_choices.0 == current_choices.0
        && stored_choices.1 == current_choices.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(super) enum ChoiceConfirmation {
    Settings,
    Context,
    Other,
}

/// A receipt is refreshed only by observed execution of an operation that applies choices.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmation_effect(operation, observed, result)))]
pub(super) fn confirms_choices(operation: ChoiceConfirmation, observed: bool) -> bool {
    observed
        && matches!(
            operation,
            ChoiceConfirmation::Settings | ChoiceConfirmation::Context
        )
}

/// A fresh native reopen may apply the choices before publishing an idle writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_reopen(reopened, applied, active, result)))]
pub(crate) fn restore_choices_on_native_reopen(
    reopened: bool,
    applied: bool,
    active: bool,
) -> bool {
    reopened && !applied && !active
}
