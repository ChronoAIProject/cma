use cma_sandbox_adapter::hosted_capture_offer;
use vstd::prelude::*;

verus! {
pub fn check_hosted_capture_offer() {
    let mut slot = None;
    let admitted = hosted_capture_offer(&mut slot, 7u64);
    let retained = slot;
    let excess = hosted_capture_offer(&mut slot, 19u64);
    assert(admitted == Ok(()) && retained == Some(7) && excess == Err(19) && slot == Some(7)); // checks hosted_capture_offer_rule with check_hosted_capture_offer in update_capture::one_frame_retains_first_update
}
}
