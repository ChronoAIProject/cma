use cma_service_auth::{plan_lookup, Lookup};
use vstd::prelude::*;

verus! {

pub fn check_lookup_order() {
    let hit = plan_lookup(Some((1u32, true)), Some(2u32), Some(3u32), Some(4u32));
    assert(hit == Lookup::Cached(1u32)); // checks lookup_plan as key-lookup with lookup::check_lookup_order in cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown
    let join = plan_lookup(Some((1u32, false)), Some(2u32), Some(3u32), Some(4u32));
    assert(join == Lookup::Join(2u32));
    let missing = plan_lookup(Some((1u32, false)), None::<u32>, Some(3u32), Some(4u32));
    assert(missing == Lookup::UnknownKey);
    let failure = plan_lookup(None::<(u32, bool)>, None::<u32>, Some(3u32), Some(4u32));
    assert(failure == Lookup::Cooldown(4u32, 3u32));
    let throttled = plan_lookup(None::<(u32, bool)>, None::<u32>, Some(3u32), None::<u32>);
    assert(throttled == Lookup::Throttled);
    let refresh = plan_lookup(Some((1u32, false)), None::<u32>, None::<u32>, Some(4u32));
    assert(refresh == Lookup::StartRefresh);
}

}
