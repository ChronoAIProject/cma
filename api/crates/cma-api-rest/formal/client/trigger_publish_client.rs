use cma_api_rest::trigger_publish_rules::{public_preview_cache, trigger_write_authority, TriggerWrite, TriggerWriteAuthority};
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

}
