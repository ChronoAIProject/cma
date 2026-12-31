verus! {

pub open spec fn hosted_observation_update_rule(tag: Option<&str>, result: bool) -> bool {
    result == (tag is Some && (tag->Some_0@ == "session_info_update"@ || tag->Some_0@ == "usage_update"@))
}

pub open spec fn hosted_observation_frame_rule<T>(
    method: Option<&str>, session: Option<&str>, update: Option<&T>, result: Option<&T>,
) -> bool {
    if method is Some && method->Some_0@ == "session/update"@ && session is Some {
        result == update
    } else {
        result is None
    }
}

pub open spec fn hosted_observation_fields_rule<M, U>(
    metadata: Option<M>, usage: Option<U>, result: ObservationFields<M,U>,
) -> bool {
    match result {
        ObservationFields::Metadata(value) => metadata == Some(value),
        ObservationFields::Usage(value) => metadata is None && usage == Some(value),
        ObservationFields::None => metadata is None && usage is None,
    }
}

pub open spec fn hosted_observation_source_rule(
    value: Option<&str>, result: Option<DescriptionSource>,
) -> bool {
    match result {
        Some(DescriptionSource::ProviderTitle) =>
            value is Some && value->Some_0@ == "provider_title"@,
        Some(DescriptionSource::PromptPreview) =>
            value is Some && value->Some_0@ == "prompt_preview"@,
        None => value is None
            || (value->Some_0@ != "provider_title"@ && value->Some_0@ != "prompt_preview"@),
    }
}

pub open spec fn hosted_observation_description_input_rule(
    input: Option<&str>, position: Option<&str>, result: Option<(&str, bool)>,
) -> bool {
    match result {
        Some((selected, current)) =>
            input == Some(selected) && position is Some
                && (if current { position->Some_0@ == "current"@ } else { position->Some_0@ == "first"@ }),
        None => input is None || position is None
            || (position->Some_0@ != "current"@ && position->Some_0@ != "first"@),
    }
}

pub open spec fn hosted_observation_storage_rule(
    base: usize, strings: (usize, usize, usize), result: Option<usize>,
) -> bool {
    let total = base as int + strings.0 as int + strings.1 as int + strings.2 as int;
    match result {
        Some(bytes) => total == bytes as int,
        None => total > usize::MAX as int,
    }
}

pub open spec fn hosted_observation_usage_rule(
    turn: Option<&str>,
    counters: (Option<u64>, Option<u64>, Option<u64>, Option<u64>, Option<u64>),
    result: Option<UsageRequired<'_>>,
) -> bool {
    match result {
        Some(usage) => turn == Some(usage.turn)
            && counters.0 == Some(usage.input)
            && counters.1 == Some(usage.output)
            && counters.2 == Some(usage.last_input)
            && counters.3 == Some(usage.last_output)
            && counters.4 == Some(usage.context_used),
        None => turn is None || counters.0 is None || counters.1 is None
            || counters.2 is None || counters.3 is None || counters.4 is None,
    }
}

}
