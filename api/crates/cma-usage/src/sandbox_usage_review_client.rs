use super::*;

verus! {

pub fn check_standard_checkpoint(sandbox: &Observation, at: &str)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(at@), Some(0)),
{
    let result = observe(None, sandbox, 2, at, true);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::standard_observation_rule as lifecycle_standard_checkpoint with check_standard_checkpoint in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_funded_checkpoint(sandbox: &Observation, at: &str)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(at@), Some(0)),
{
    let result = observe_funded_checkpoint(None, sandbox, 2, at);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::funded_checkpoint_rule as lifecycle_funded_checkpoint with check_funded_checkpoint in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_capture_checkpoint(sandbox: &Observation, at: &str)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(at@), Some(0)),
{
    let result = observe_capture_checkpoint(None, sandbox, 2, at);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::capture_checkpoint_rule as lifecycle_capture_checkpoint with check_capture_checkpoint in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_observe_inner_timestamp(sandbox: &Observation, at: &str)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(at@), Some(0)),
{
    let result = observe_inner(None, sandbox, 2, at, true, false);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::observation_adapter_rule as lifecycle_observation_adapter with check_observe_inner_timestamp in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

}
