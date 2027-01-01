use cma_sandbox_adapter::native_home_inventory_policy::*;
use vstd::prelude::*;

verus! {

pub fn inventory_prefix_respects_zero_list_and_order() {
    let disabled = home_inventory_prefix(true, true, true);
    let legacy = home_inventory_prefix(false, true, true);
    let claims = home_inventory_prefix(false, false, true);
    let native = home_inventory_prefix(false, false, false);
    assert(disabled is Refuse && legacy is Legacy && claims is Claims && native is Native); // checks home_inventory_prefix_rule with native_home_inventory::inventory_prefix_respects_zero_list_and_order in native_home_inventory::native_home_inventory_preserves_the_checkpoint
}

pub fn a_cached_absence_never_repeats_the_read() {
    let unread = home_inventory_reads_child(&None::<Option<u8>>);
    let absent = home_inventory_reads_child(&Some(None::<u8>));
    let present = home_inventory_reads_child(&Some(Some(2u8)));
    assert(unread && !absent && !present); // checks home_inventory_reads_child_rule with native_home_inventory::a_cached_absence_never_repeats_the_read in native_home_inventory::native_home_inventory_preserves_the_checkpoint
}

pub fn only_rejection_resets_the_checkpoint() {
    let rejected = home_inventory_attachment_refusal(AttachmentRefusal::Rejected(2u8));
    let retry = home_inventory_attachment_refusal(AttachmentRefusal::Retry(8u8));
    assert(rejected == (2, true) && retry == (8, false)); // checks home_inventory_attachment_refusal_rule with native_home_inventory::only_rejection_resets_the_checkpoint in native_home_inventory::native_home_inventory_preserves_the_checkpoint
}

pub fn only_native_inventory_checks_the_original_request() {
    let request = 7u8;
    let legacy = home_inventory_claim_request(false, &request);
    let native = home_inventory_claim_request(true, &request);
    assert(legacy.is_none() && native.is_some() && *native.unwrap() == request); // checks home_inventory_claim_request_rule with native_home_inventory::only_native_inventory_checks_the_original_request in native_home_inventory::native_home_inventory_preserves_the_checkpoint
}

}
