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
    result == observed_choice((operation, observed))
}

pub(super) open spec fn observed_choice(delivery: (ChoiceConfirmation, bool)) -> bool {
    delivery.1 && !(delivery.0 is Other)
}

pub(super) open spec fn restart_choices(settings: Option<RestartSettings>) -> Option<(Seq<char>, u8, u8, Option<Seq<char>>)> {
    match settings {
        None => None,
        Some(settings) => Some((settings.model@, settings.effort, settings.permission,
            match settings.system_prompt { None => None, Some(prompt) => Some(prompt@) })),
    }
}

pub(super) open spec fn restart_receipt(
    actual: RestartIdentity, expected: RestartIdentity, before_generation: Option<u64>,
    actual_generation: u64, applied_revision: Option<u64>, result: bool,
) -> bool {
    let actual_identity = (actual.agent@, actual.created_at@, restart_choices(actual.settings),
        actual.boot@, actual.provision_generation, actual.operation@, actual.conversation@,
        actual.authority_fence);
    let expected_identity = (expected.agent@, expected.created_at@, restart_choices(expected.settings),
        expected.boot@, expected.provision_generation, expected.operation@, expected.conversation@,
        expected.authority_fence);
    result == (actual_identity == expected_identity && applied_revision is None
        && before_generation is Some
        && actual_generation as int == before_generation->Some_0 as int + 1)
}

pub(super) open spec fn applied_revision_receipt(tag: Option<&str>, revision: Option<i64>, result: Option<u64>) -> bool {
    if tag is Some && tag->Some_0@ == "applied"@ && revision is Some && revision->Some_0 >= 0 {
        result is Some && result->Some_0 as int == revision->Some_0 as int
    } else {
        result is None
    }
}

pub(super) open spec fn batch_confirmation(deliveries: &[(ChoiceConfirmation, bool)], result: bool) -> bool {
    result == exists|i: int| 0 <= i < deliveries@.len() && observed_choice(#[trigger] deliveries@[i])
}

pub(super) open spec fn confirmation_update_rule<T>(confirmed: bool, receipt: Option<T>, result: ConfirmationUpdate<T>) -> bool {
    if !confirmed {
        result is NoOp
    } else {
        match (receipt, result) {
            (Some(value), ConfirmationUpdate::Write { receipt }) => receipt == value,
            (None, ConfirmationUpdate::ClearNull) => true,
            _ => false,
        }
    }
}



pub(super) open spec fn choice_receipt_entry_rule<'a, T>(
    settings: Option<&'a T>, outcome: ObservationOutcome, entry: Option<(&'a T, &'static str)>,
) -> bool {
    &&& (entry is None <==> settings is None || outcome is NotAttempted)
    &&& (entry matches Some((value, tag)) ==> settings == Some(value)
        && observation_tag(outcome, true, Some(tag)))
}

pub(super) open spec fn choice_attachment_result_rule<T, E, R>(
    observed: Result<T, E>, conflict: R, result: Result<T, R>,
) -> bool {
    &&& (observed matches Ok(value) ==> result == Ok(value))
    &&& (observed is Err ==> result == Err(conflict))
}

pub(super) open spec fn choice_codec_result_rule<T, E>(observed: Result<T, E>, result: Result<T, ChoiceCorrupt<E>>) -> bool {
    &&& (observed matches Ok(value) ==> result == Ok(value))
    &&& (observed matches Err(error) ==> result == Err(ChoiceCorrupt(error)))
}

pub(super) open spec fn choice_advisory_read_rule<T, E>(observed: Result<T, E>, value: Option<T>) -> bool {
    &&& (value is None <==> observed is Err)
    &&& (value matches Some(value) ==> observed == Ok(value))
}

pub(super) open spec fn choice_warning_rule(tag: Option<&str>, warning: Option<ChoiceWarning>) -> bool {
    let model = tag matches Some(tag) && tag@ == "model_and_effort"@;
    let effort = tag matches Some(tag) && tag@ == "effort"@;
    &&& ((warning matches Some(variant) && variant is ModelAndEffort) <==> model)
    &&& ((warning matches Some(variant) && variant is Effort) <==> effort)
    &&& (warning is None <==> !model && !effort)
}

pub(super) open spec fn choice_confirmation_rule(
    kind: AgentOperationKind, delivery: AgentOperationDelivery, confirmation: (ChoiceConfirmation, bool),
) -> bool {
    &&& (confirmation.0 is Settings <==> kind is UpdateSettings)
    &&& (confirmation.0 is Context <==> kind is RefreshContext)
    &&& (confirmation.0 is Other <==> !(kind is UpdateSettings || kind is RefreshContext))
    &&& (confirmation.1 <==> delivery is ExecutionObserved)
}

}
