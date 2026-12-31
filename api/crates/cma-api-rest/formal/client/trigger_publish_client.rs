use cma_api_rest::trigger_publish_rules::public_preview_cache;
use vstd::prelude::*;

verus! {

pub fn check_public_preview_cache() {
    let unavailable = public_preview_cache(503);
    assert(!unavailable); // checks public_preview_cache_rule with trigger_publish_client::check_public_preview_cache in public_preview_cache_preserves_exact_statuses
    let found = public_preview_cache(200);
    let missing = public_preview_cache(404);
    assert(found && missing);
}

}
