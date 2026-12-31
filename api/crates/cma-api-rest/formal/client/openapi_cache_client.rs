use cma_api_rest::openapi_cache_rules::openapi_warm_slots;
use vstd::prelude::*;

verus! {

pub fn check_openapi_warm_slots(full: &u8, focused: &u8) {
    let order = openapi_warm_slots(full, focused);
    assert(*order.0 == *full && *order.1 == *focused); // checks openapi_warm_slots_rule with openapi_cache_client::check_openapi_warm_slots in openapi_cache_warms_full_before_focused
    let ordinary = openapi_warm_slots(&5u8, &9u8);
    assert(*ordinary.0 == 5 && *ordinary.1 == 9);
}

}
