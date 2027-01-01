use cma_sandbox_contract::ingress_budget::{
    failure::AdmissionRefusal,
    watch_layout::{watch_backing_bytes, WatchLayout},
};
use vstd::prelude::*;

verus! {

pub fn check_ingress_watch_layout(
    supported: bool,
    layout: WatchLayout,
) {
    let result = watch_backing_bytes(supported, layout);
    if !supported {
        let platform_refusal = result matches Err(AdmissionRefusal::InvalidPlan { phase })
            && phase == "unsupported watch platform layout";
        assert(platform_refusal); // checks ingress_watch_layout_rule with ingress_watch_client::check_ingress_watch_layout in ingress_watch::watch_backing_charges_the_complete_layout_and_keeps_refusal_order
    } else if layout.value_align > 0 && layout.notify_align > 0 && layout.word_align > 0
        && layout.value_size == 16 && layout.value_align == 8
        && layout.notify_size == 24 && layout.notify_align == 8
        && layout.word_size == 8 && layout.word_align == 8
        && layout.lock_backing == 9 * 64 && layout.reservation_size == 48
        && layout.reservation_align == 8 {
        assert(result == Ok(1056));
    }
}

}
