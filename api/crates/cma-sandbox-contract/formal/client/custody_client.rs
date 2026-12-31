use cma_sandbox_contract::ingress_budget::custody::{release_slot, same_custody_address};
use vstd::prelude::*;

verus! {

pub fn check_release_slot() {
    let mut slot = Some(42u64);
    let first = release_slot(&mut slot);
    let ghost cleared = slot.is_none();
    let second = release_slot(&mut slot);
    assert(cleared && first == Some(42u64) && second.is_none() && slot.is_none()); // checks release_slot_rule with custody_client::check_release_slot in ingress_custody::a_custody_slot_releases_the_original_value_once
}


pub fn check_custody_identity() {
    let same = same_custody_address(13, 13);
    let other = same_custody_address(13, 17);
    assert(same && !other); // checks custody_identity_rule with custody_client::check_custody_identity in ingress_custody::shared_custody_tracks_allocation_identity_and_keeps_the_original_payload
}

}
