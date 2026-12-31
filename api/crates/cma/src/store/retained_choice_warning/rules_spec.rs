verus! {

pub(super) open spec fn attempt_observation(
    outcome: ObservationOutcome, attempted_at: u64, applied_at: Option<u64>,
    writer_published: bool, result: bool,
) -> bool {
    let stale = match applied_at {
        Some(revision) => attempted_at < revision,
        None => false,
    };
    result == (
        !stale && ((outcome is ModelAndEffortRefused) || (outcome is EffortRefused)
            || (outcome is Applied && writer_published))
    )
}

pub(super) open spec fn observation_tag(outcome: ObservationOutcome, has_choices: bool, result: Option<&str>) -> bool {
    &&& (result is None) == (!has_choices || outcome is NotAttempted)
    &&& (result is Some && result->Some_0@ == "applied"@) == (has_choices && outcome is Applied)
    &&& (result is Some && result->Some_0@ == "model_and_effort"@) == (has_choices && outcome is ModelAndEffortRefused)
    &&& (result is Some && result->Some_0@ == "effort"@) == (has_choices && outcome is EffortRefused)
}

pub(super) open spec fn observation_identity(
    saved: ChoiceIdentity, attached: ChoiceIdentity, stored_choices: (&str, &str),
    current_choices: (&str, &str), agent_generation: u64, result: bool,
) -> bool {
    let saved_coordinates = (saved.runtime@, saved.provision_generation, saved.conversation@, saved.boot@, saved.operation@, saved.fence, saved.generation);
    let live_coordinates = (attached.runtime@, attached.provision_generation, attached.conversation@, attached.boot@, attached.operation@, attached.fence, attached.generation);
    result == (saved_coordinates == live_coordinates
        && saved.generation as int == agent_generation as int
        && (stored_choices.0@, stored_choices.1@) == (current_choices.0@, current_choices.1@))
}

pub(super) open spec fn confirmation_effect(operation: ChoiceConfirmation, observed: bool, result: bool) -> bool {
    result == (observed && !(operation is Other))
}

pub(super) open spec fn retained_reopen(reopened: bool, applied: bool, active: bool, result: bool) -> bool {
    result == (reopened && !(applied || active))
}

}
