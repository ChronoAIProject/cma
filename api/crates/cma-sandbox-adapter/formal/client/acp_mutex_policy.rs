use cma_sandbox_adapter::hosted_acp_mutex_policy::*;
use vstd::prelude::*;

verus! {

pub fn route(admitted: bool, bytes: Option<usize>) {
    let actual = mutex_backing_route(admitted, bytes);
    let legacy = mutex_backing_route(false,None);
    let unsupported = mutex_backing_route(true,None);
    let inline = mutex_backing_route(true,Some(0));
    let allocated = mutex_backing_route(true,Some(64));
    assert((match actual { // checks mutex_backing_route_rule with acp_mutex_policy::route in acp_mutex_policy::mutex_backing_preserves_legacy_unsupported_and_zero_byte_reserve
        MutexBackingRoute::Legacy=> !admitted,
        MutexBackingRoute::Unsupported=> admitted && bytes is None,
        MutexBackingRoute::Reserve(value)=> admitted && bytes == Some(value),
    }) && legacy is Legacy && unsupported is Unsupported && inline == MutexBackingRoute::Reserve(0) && allocated == MutexBackingRoute::Reserve(64));
}

pub fn initialize(reserved: bool) {
    let actual = mutex_backing_initialize(reserved);
    let charged = mutex_backing_initialize(true);
    let uncharged = mutex_backing_initialize(false);
    assert(actual == reserved && charged && !uncharged); // checks mutex_backing_initialize_rule with acp_mutex_policy::initialize in acp_mutex_policy::mutex_backing_preserves_legacy_unsupported_and_zero_byte_reserve
}

}
