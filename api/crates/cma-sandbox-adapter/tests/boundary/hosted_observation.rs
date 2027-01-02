use cma_sandbox_adapter::hosted_observation::{
    retained_output_position, retained_settings_debug_fields, RetainedOutputObservation as Output,
    RetainedSettingsDebugValue as Field,
};

#[test]
fn retained_output_preserves_commit_and_uncommitted_defaults() {
    assert_eq!(
        retained_output_position(Output::Uncommitted(None)),
        (None, 0, None)
    );
    assert_eq!(
        retained_output_position(Output::Uncommitted(Some("first"))),
        (Some("first"), 0, None),
    );
    assert_eq!(
        retained_output_position(Output::Committed("second", 37, "digest")),
        (Some("second"), 37, Some("digest")),
    );
}

#[test]
fn retained_settings_expose_only_the_ordered_public_fields() {
    for (instructions, present) in [(None, false), (Some(""), true), (Some("opaque"), true)] {
        let fields = retained_settings_debug_fields(1u8, 2u16, 3u32, instructions);
        assert!(matches!(
            fields,
            [
                ("permission", Field::Permission(1)),
                ("model", Field::Model(2)),
                ("reasoning_effort", Field::ReasoningEffort(3)),
                ("has_restart_instructions", Field::HasRestartInstructions(actual)),
            ] if actual == present,
        ));
    }
}
