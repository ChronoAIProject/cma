verus! {

pub open spec fn retained_output_position_result(
    observed: RetainedOutputObservation<'_>,
    result: (Option<&str>, u64, Option<&str>),
) -> bool {
    match observed {
        RetainedOutputObservation::Uncommitted(stream) => result == (stream, 0u64, None),
        RetainedOutputObservation::Committed(stream, cursor, digest) =>
            result == (Some(stream), cursor, Some(digest)),
    }
}

pub open spec fn retained_settings_debug_fields_result<P, M, E>(
    permission: P,
    model: M,
    effort: E,
    instructions: Option<&str>,
    fields: RetainedSettingsDebugFields<P, M, E>,
) -> bool {
    &&& fields@[0] == ("permission", RetainedSettingsDebugValue::Permission(permission))
    &&& fields@[1] == ("model", RetainedSettingsDebugValue::Model(model))
    &&& fields@[2] == ("reasoning_effort", RetainedSettingsDebugValue::ReasoningEffort(effort))
    &&& fields@[3] == ("has_restart_instructions",
        RetainedSettingsDebugValue::HasRestartInstructions(instructions is Some))
}

}
