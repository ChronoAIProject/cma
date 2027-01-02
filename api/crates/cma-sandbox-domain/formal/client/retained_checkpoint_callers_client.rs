use cma_sandbox_domain::retained_checkpoint_callers::*;
use vstd::prelude::*;

verus! {

pub fn checkpoint_history_keeps_first_refusal_and_epoch_order() {
    let empty = checked_checkpoint_history(None, None, 7u8);
    let previous = checked_checkpoint_history(Some(3), Some((2, Err(3u8))), 7);
    let equal = checked_checkpoint_history(Some(3), Some((3, Ok(()))), 7u8);
    let ordered = checked_checkpoint_history(Some(3), Some((2, Ok(()))), 7u8);
    assert(empty == Ok(()) && previous == Err(3u8) && equal == Err(7u8) && ordered == Ok(())); // checks checked_checkpoint_history_rule with retained_checkpoint_callers_client::checkpoint_history_keeps_first_refusal_and_epoch_order in retained_checkpoint_callers::checkpoint_history_preserves_refusal_and_epoch
}

pub fn background_authority_uses_the_original_generation() {
    proof { reveal_strlit("owner"); reveal_strlit("capture"); }
    let checked = background_checkpoint_facts_valid(BackgroundCheckpointFacts {
        home_sandbox: "owner", sandbox: "owner", epoch: 7, high_water: 7, capture: "capture",
        expected_capture: "capture", started_at: Some(1), ready_at: Some(2), next_fence: 1,
        lease: None, published: false, cancelled: false, generation: Some(3),
    });
    let missing = background_checkpoint_facts_valid(BackgroundCheckpointFacts {
        home_sandbox: "owner", sandbox: "owner", epoch: 7, high_water: 7, capture: "capture",
        expected_capture: "capture", started_at: Some(1), ready_at: Some(2), next_fence: 1,
        lease: None, published: false, cancelled: false, generation: None,
    });
    assert(checked && !missing); // checks background_checkpoint_facts_rule with retained_checkpoint_callers_client::background_authority_uses_the_original_generation in retained_checkpoint_callers::background_checkpoint_preserves_authority_snapshot_and_upload
}

pub fn ready_snapshot_follows_its_validation() {
    let absent = checked_background_snapshot(None::<(Result<(), u8>, bool)>);
    let failed = checked_background_snapshot(Some((Err(3u8), true)));
    let pending = checked_background_snapshot(Some((Ok::<(), u8>(()), false)));
    let ready = checked_background_snapshot(Some((Ok::<(), u8>(()), true)));
    assert(absent == Ok(false) && failed == Err(3u8) && pending == Ok(false) && ready == Ok(true)); // checks checked_background_snapshot_rule with retained_checkpoint_callers_client::ready_snapshot_follows_its_validation in retained_checkpoint_callers::background_checkpoint_preserves_authority_snapshot_and_upload
}

pub fn upload_requires_the_actual_ready_job() {
    let absent = checked_background_upload(None::<u8>, None, 7u8);
    let pending = checked_background_upload(Some(19u8), Some(false), 7u8);
    let uploaded = checked_background_upload(Some(19u8), Some(true), 7u8);
    assert(absent == Ok(None) && pending == Err(7u8) && uploaded == Ok(Some(19u8))); // checks checked_background_upload_rule with retained_checkpoint_callers_client::upload_requires_the_actual_ready_job in retained_checkpoint_callers::background_checkpoint_preserves_authority_snapshot_and_upload
}

pub fn manifest_validation_keeps_the_computation_refusal(computed: String, retained: &str)
    requires computed@ == retained@,
{
    let valid = checked_checkpoint_manifest(Ok(computed), retained, 7u8);
    let refused = checked_checkpoint_manifest(Err(3u8), retained, 7u8);
    assert(valid == Ok(()) && refused == Err(3u8)); // checks checked_checkpoint_manifest_rule with retained_checkpoint_callers_client::manifest_validation_keeps_the_computation_refusal in retained_checkpoint_callers::checkpoint_manifest_keeps_the_actual_computed_outcome
}

}
