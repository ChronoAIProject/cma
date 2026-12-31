use cma_api_rest::trigger_publish_rules::{
    public_preview_cache, trigger_command_stage, trigger_placement_filter,
    trigger_publisher_capability, trigger_write_authority,
    TriggerCommandStage, TriggerWrite, TriggerWriteAuthority,
};
use cma_types::Capability;
use vstd::prelude::*;

verus! {

pub fn check_public_preview_cache() {
    let unavailable = public_preview_cache(503);
    assert(!unavailable); // checks public_preview_cache_rule with trigger_publish_client::check_public_preview_cache in public_preview_cache_preserves_exact_statuses
    let found = public_preview_cache(200);
    let missing = public_preview_cache(404);
    assert(found && missing);
}

pub fn check_trigger_write_authority(id: &str) {
    let delete = trigger_write_authority(TriggerWrite::Delete(id));
    assert(delete is Publisher); // checks trigger_write_authority_rule with trigger_publish_client::check_trigger_write_authority in trigger_write_authority_preserves_archive_replay
    let create = trigger_write_authority(TriggerWrite::Create);
    let publish = trigger_write_authority(TriggerWrite::Publish(id));
    let update = trigger_write_authority(TriggerWrite::Update(id));
    let placement = trigger_write_authority(TriggerWrite::RetirePlacement(id));
    assert(create is Publisher);
    assert(publish == TriggerWriteAuthority::ExistingOwner(id));
    assert(update == TriggerWriteAuthority::ExistingOwner(id));
    assert(placement == TriggerWriteAuthority::ExistingOwner(id));
}

pub fn check_trigger_command_stage(guard: u8, body: u16, refusal: u32) {
    let decoder = trigger_command_stage::<_, u16, _>(Ok((guard, Err(refusal))));
    assert(decoder == TriggerCommandStage::RetainBodyRefusal(guard, refusal)); // checks trigger_command_stage_rule with trigger_publish_client::check_trigger_command_stage in trigger_stage_keeps_claim_for_decoding_refusal
    let replay = trigger_command_stage::<u8, u16, _>(Err(refusal));
    let fresh = trigger_command_stage(Ok((guard, Ok::<_, u32>(body))));
    assert(replay == TriggerCommandStage::ReturnResponse(refusal));
    assert(fresh == TriggerCommandStage::Execute(guard, body));
}

pub fn check_trigger_publisher_capability() {
    let capability = trigger_publisher_capability();
    assert(capability == Capability::PublishTriggers); // checks trigger_publisher_capability_rule with trigger_publish_client::check_trigger_publisher_capability in trigger_publisher_requires_exact_capability
}

pub fn check_trigger_placement_filter<E>(error: E, include_retired: bool) {
    let rejected = trigger_placement_filter(Err(error));
    assert(rejected.is_none()); // checks trigger_placement_filter_rule with trigger_publish_client::check_trigger_placement_filter in trigger_placement_filter_preserves_query_outcome
    let selected = trigger_placement_filter(Ok::<bool, E>(include_retired));
    assert(selected == Some(include_retired));
    let explicit_retired = trigger_placement_filter(Ok::<bool, u8>(true));
    let active_only = trigger_placement_filter(Ok::<bool, u8>(false));
    assert(explicit_retired == Some(true) && active_only == Some(false));
}

}
