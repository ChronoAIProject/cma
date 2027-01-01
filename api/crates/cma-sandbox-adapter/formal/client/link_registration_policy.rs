use cma_sandbox_adapter::hosted_link_registration_policy::*;
use vstd::prelude::*;

verus! {

pub fn full_orders() {
    let exact = link_unseen_orders_match([(1,2),(3,4)],[(1,2),(3,4)]);
    let late = link_unseen_orders_match([(1,2),(3,4)],[(1,2),(3,5)]);
    assert(exact && !late); // checks link_unseen_orders_rule with link_registration_policy::full_orders in link_registration::registered_epochs_and_receipts_must_match
}

pub fn retained_receipt() {
    let exact = link_retained_receipt_allowed(true,4,4);
    let stream = link_retained_receipt_allowed(false,4,4);
    let old = link_retained_receipt_allowed(true,4,3);
    assert(exact && !stream && !old); // checks link_retained_receipt_rule with link_registration_policy::retained_receipt in link_registration::registered_epochs_and_receipts_must_match
}

pub fn registration_route() {
    let changed = link_registration_route((1,2),(1,3),Some(7u64),8u64);
    let proof = link_registration_route((1,2),(1,2),Some(7u64),8u64);
    let existing = link_registration_route((1,2),(1,2),None::<u64>,8u64);
    assert(changed is Refuse && proof == RegistrationRoute::Verify(7) && existing == RegistrationRoute::Existing(8)); // checks link_registration_route_rule with link_registration_policy::registration_route in link_registration::registered_epochs_and_receipts_must_match
}

pub fn nonzero_id() {
    let first = next_link_id(0);
    let next = next_link_id(6);
    let wrapping = next_link_id(u64::MAX);
    assert(first == 1 && next == 7 && wrapping == 1); // checks next_link_id_rule with link_registration_policy::nonzero_id in link_registration::registered_epochs_and_receipts_must_match
}

pub fn cleanup_id() {
    let original = link_registration_cleanup_matches(Some(7),7);
    let replaced = link_registration_cleanup_matches(Some(8),7);
    let gone = link_registration_cleanup_matches(None,7);
    assert(original && !replaced && !gone); // checks link_registration_cleanup_rule with link_registration_policy::cleanup_id in link_registration::registered_epochs_and_receipts_must_match
}

}
