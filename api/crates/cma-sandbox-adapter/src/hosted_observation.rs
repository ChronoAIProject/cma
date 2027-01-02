//! Values exposed by retained Hosted output and settings diagnostics.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("hosted_observation_spec.rs");

/// The stored form of the retained control output.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedOutputObservation<'a> {
    Uncommitted(Option<&'a str>),
    Committed(&'a str, u64, &'a str),
}

/// Rule — An uncommitted output keeps its optional stream, with cursor zero and no digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_output_position_result(observed, result)))]
pub fn retained_output_position(
    observed: RetainedOutputObservation<'_>,
) -> (Option<&str>, u64, Option<&str>) {
    match observed {
        RetainedOutputObservation::Uncommitted(stream) => (stream, 0, None),
        RetainedOutputObservation::Committed(stream, cursor, digest) => {
            (Some(stream), cursor, Some(digest))
        }
    }
}

/// One public diagnostic value, with restart instructions represented only by presence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedSettingsDebugValue<Permission, Model, Effort> {
    Permission(Permission),
    Model(Model),
    ReasoningEffort(Effort),
    HasRestartInstructions(bool),
}

/// Each selected field carries its diagnostic name and a value to format.
pub type RetainedSettingsDebugFields<P, M, E> =
    [(&'static str, RetainedSettingsDebugValue<P, M, E>); 4];

/// Rule — Expose permission, model, reasoning effort and only the presence of restart instructions, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures retained_settings_debug_fields_result(permission, model, effort, instructions, fields)))]
pub fn retained_settings_debug_fields<P, M, E>(
    permission: P,
    model: M,
    effort: E,
    instructions: Option<&str>,
) -> RetainedSettingsDebugFields<P, M, E> {
    use RetainedSettingsDebugValue::{HasRestartInstructions, Model, Permission, ReasoningEffort};

    [
        ("permission", Permission(permission)),
        ("model", Model(model)),
        ("reasoning_effort", ReasoningEffort(effort)),
        (
            "has_restart_instructions",
            HasRestartInstructions(instructions.is_some()),
        ),
    ]
}
