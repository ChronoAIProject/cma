use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationKind};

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) struct RestartSettings<'a> {
    pub(super) model: &'a str,
    pub(super) effort: u8,
    pub(super) permission: u8,
    pub(super) system_prompt: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) struct RestartIdentity<'a> {
    pub(super) agent: &'a str,
    pub(super) created_at: &'a str,
    pub(super) settings: Option<RestartSettings<'a>>,
    pub(super) boot: &'a str,
    pub(super) provision_generation: u64,
    pub(super) operation: &'a str,
    pub(super) conversation: &'a str,
    pub(super) authority_fence: u64,
}

/// Accept only the exact Restart attachment at the next conversation generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_receipt(actual, expected, before_generation, actual_generation, applied_revision, result)))]
pub(super) fn restart_receipt_matches(
    actual: RestartIdentity<'_>,
    expected: RestartIdentity<'_>,
    before_generation: Option<u64>,
    actual_generation: u64,
    applied_revision: Option<u64>,
) -> bool {
    let settings_match = match (actual.settings, expected.settings) {
        (None, None) => true,
        (Some(actual), Some(expected)) => {
            actual.model == expected.model
                && actual.effort == expected.effort
                && actual.permission == expected.permission
                && match (actual.system_prompt, expected.system_prompt) {
                    (None, None) => true,
                    (Some(actual), Some(expected)) => actual == expected,
                    _ => false,
                }
        }
        _ => false,
    };
    let generation_matches = match before_generation {
        Some(previous) => previous < u64::MAX && actual_generation == previous + 1,
        None => false,
    };
    actual.agent == expected.agent
        && actual.created_at == expected.created_at
        && settings_match
        && applied_revision.is_none()
        && actual.boot == expected.boot
        && actual.provision_generation == expected.provision_generation
        && actual.operation == expected.operation
        && actual.conversation == expected.conversation
        && generation_matches
        && actual.authority_fence == expected.authority_fence
}

/// Read a nonnegative revision only from an applied receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures applied_revision_receipt(tag, revision, result)))]
pub(super) fn applied_revision_from_receipt(
    tag: Option<&str>,
    revision: Option<i64>,
) -> Option<u64> {
    match (tag, revision) {
        (Some(tag), Some(revision)) if tag == "applied" && revision >= 0 => Some(revision as u64),
        _ => None,
    }
}

/// A batch confirms choices when any delivery observed settings or context execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_confirmation(deliveries, result)))]
pub(super) fn confirms_choice_batch(deliveries: &[(ChoiceConfirmation, bool)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= deliveries.len(),
            forall|i: int| 0 <= i < index ==> !observed_choice(#[trigger] deliveries@[i]),
        decreases deliveries.len() - index,
    ))]
    while index < deliveries.len() {
        let (operation, observed) = deliveries[index];
        if confirms_choices(operation, observed) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum ConfirmationUpdate<T> {
    NoOp,
    Write { receipt: T },
    ClearNull,
}

/// A confirmed write replaces the receipt or explicitly clears it if unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmation_update_rule(confirmed, receipt, result)))]
pub(super) fn confirmation_update<T>(confirmed: bool, receipt: Option<T>) -> ConfirmationUpdate<T> {
    match (confirmed, receipt) {
        (true, Some(receipt)) => ConfirmationUpdate::Write { receipt },
        (true, None) => ConfirmationUpdate::ClearNull,
        (false, _) => ConfirmationUpdate::NoOp,
    }
}

// Rule — Only a retained setting and an acknowledged outcome supply publication fields.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures choice_receipt_entry_rule(settings, outcome, entry)))]
pub(super) fn choice_receipt_entry<'a, T>(
    settings: Option<&'a T>,
    outcome: ObservationOutcome,
) -> Option<(&'a T, &'static str)> {
    let Some(settings) = settings else {
        return None;
    };
    match receipt_tag(outcome, true) {
        Some(tag) => Some((settings, tag)),
        None => None,
    }
}

// Rule — A malformed attachment coordinate is a conflict at the writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures choice_attachment_result_rule(observed, conflict, result)))]
pub(super) fn choice_attachment_result<T, E, R>(
    observed: Result<T, E>,
    conflict: R,
) -> Result<T, R> {
    match observed {
        Ok(value) => Ok(value),
        Err(_) => Err(conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) struct ChoiceCorrupt<E>(pub(super) E);

// Rule — Assign the corrupt outcome to the exact failing codec result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures choice_codec_result_rule(observed, result)))]
pub(super) fn choice_codec_result<T>(
    observed: Result<T, String>,
) -> Result<T, ChoiceCorrupt<String>> {
    match observed {
        Ok(value) => Ok(value),
        Err(error) => Err(ChoiceCorrupt(error)),
    }
}

// Rule — A failed legacy advisory read supplies no current observation.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures choice_advisory_read_rule(observed, value)))]
pub(super) fn choice_advisory_read<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum ChoiceWarning {
    ModelAndEffort,
    Effort,
}

// Rule — Display only the two published warning tags.
#[cfg_attr(verus_keep_ghost, verus_spec(warning => ensures choice_warning_rule(tag, warning)))]
pub(super) fn choice_warning(tag: Option<&str>) -> Option<ChoiceWarning> {
    match tag {
        Some(tag) if tag == "model_and_effort" => Some(ChoiceWarning::ModelAndEffort),
        Some(tag) if tag == "effort" => Some(ChoiceWarning::Effort),
        _ => None,
    }
}

// Rule — Only UpdateSettings and RefreshContext are choice writes. A write-confirmed delivery is not execution.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmation => ensures choice_confirmation_rule(kind, delivery, confirmation)))]
pub(super) fn choice_confirmation(
    kind: AgentOperationKind,
    delivery: AgentOperationDelivery,
) -> (ChoiceConfirmation, bool) {
    let kind = match kind {
        AgentOperationKind::UpdateSettings => ChoiceConfirmation::Settings,
        AgentOperationKind::RefreshContext => ChoiceConfirmation::Context,
        _ => ChoiceConfirmation::Other,
    };
    (
        kind,
        matches!(delivery, AgentOperationDelivery::ExecutionObserved),
    )
}
