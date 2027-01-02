use cma_sandbox_adapter::hosted_observation::{
    retained_output_position, retained_settings_debug_fields, RetainedOutputObservation as Output,
    RetainedSettingsDebugValue as Field,
};
use vstd::prelude::*;

verus! {

pub fn check_retained_output_position() {
    let absent = retained_output_position(Output::Uncommitted(None));
    let uncommitted = retained_output_position(Output::Uncommitted(Some("first")));
    let committed = retained_output_position(Output::Committed("second", 37, "digest"));
    assert(absent == (None, 0u64, None) && uncommitted == (Some("first"), 0u64, None) && committed == (Some("second"), 37u64, Some("digest"))); // checks retained_output_position_result with hosted_observation_client::check_retained_output_position in hosted_observation::retained_output_preserves_commit_and_uncommitted_defaults
}

pub fn check_retained_settings_debug_fields() {
    let absent = retained_settings_debug_fields(1u8, 2u16, 3u32, None);
    let present = retained_settings_debug_fields(1u8, 2u16, 3u32, Some("instruction"));
    assert(present@[0] == ("permission", Field::Permission(1u8)) && present@[1] == ("model", Field::Model(2u16)) && present@[2] == ("reasoning_effort", Field::ReasoningEffort(3u32)) && present@[3] == ("has_restart_instructions", Field::HasRestartInstructions(true)) && absent@[3] == ("has_restart_instructions", Field::HasRestartInstructions(false))); // checks retained_settings_debug_fields_result with hosted_observation_client::check_retained_settings_debug_fields in hosted_observation::retained_settings_expose_only_the_ordered_public_fields
}

}
