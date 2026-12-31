#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_update_rule(tag, result)))]
pub fn hosted_observation_update(tag: Option<&str>) -> bool {
    match tag {
        Some(tag) => tag == "session_info_update" || tag == "usage_update",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_frame_rule(method, session, update, result)))]
pub fn hosted_observation_frame<'a, T>(
    method: Option<&str>,
    session: Option<&str>,
    update: Option<&'a T>,
) -> Option<&'a T> {
    match (method, session) {
        (Some(method), Some(_)) if method == "session/update" => update,
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationFields<M, U> {
    Metadata(M),
    Usage(U),
    None,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_fields_rule(metadata, usage, result)))]
pub fn hosted_observation_fields<M, U>(
    metadata: Option<M>,
    usage: Option<U>,
) -> ObservationFields<M, U> {
    match (metadata, usage) {
        (Some(value), _) => ObservationFields::Metadata(value),
        (None, Some(value)) => ObservationFields::Usage(value),
        (None, None) => ObservationFields::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DescriptionSource {
    ProviderTitle,
    PromptPreview,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_source_rule(value, result)))]
pub fn hosted_observation_source(value: Option<&str>) -> Option<DescriptionSource> {
    match value {
        Some(value) if value == "provider_title" => Some(DescriptionSource::ProviderTitle),
        Some(value) if value == "prompt_preview" => Some(DescriptionSource::PromptPreview),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_description_input_rule(input, position, result)))]
pub fn hosted_observation_description_input<'a>(
    input: Option<&'a str>,
    position: Option<&str>,
) -> Option<(&'a str, bool)> {
    match (input, position) {
        (Some(input), Some(position)) if position == "current" => Some((input, true)),
        (Some(input), Some(position)) if position == "first" => Some((input, false)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_storage_rule(base, strings, result)))]
pub fn hosted_observation_storage(base: usize, strings: (usize, usize, usize)) -> Option<usize> {
    let total = base.checked_add(strings.0)?;
    let total = total.checked_add(strings.1)?;
    total.checked_add(strings.2)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageRequired<'a> {
    pub turn: &'a str,
    pub input: u64,
    pub output: u64,
    pub last_input: u64,
    pub last_output: u64,
    pub context_used: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_observation_usage_rule(turn, counters, result)))]
pub fn hosted_observation_usage(
    turn: Option<&str>,
    counters: (
        Option<u64>,
        Option<u64>,
        Option<u64>,
        Option<u64>,
        Option<u64>,
    ),
) -> Option<UsageRequired<'_>> {
    Some(UsageRequired {
        turn: turn?,
        input: counters.0?,
        output: counters.1?,
        last_input: counters.2?,
        last_output: counters.3?,
        context_used: counters.4?,
    })
}
