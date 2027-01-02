use cma_usage::{delivery_sweep::*, opening_delivery::EventDisposition};
use vstd::prelude::*;

verus! {

pub fn check_delivery_pages() {
    let ordinary = delivery_pages(false);
    let due = delivery_pages(true);
    assert(ordinary.0 is Waiting && ordinary.1 is Inventory && due.0 is Inventory && due.1 is Waiting); // checks delivery_pages_rule as delivery_pages with delivery_sweep_client::check_delivery_pages in delivery_chooses_waiting_heads_and_first_inventory_audits
}

pub fn check_delivery_visit(
    stream: &str, namespace: &str, allocated: &DeliveryMember, foreign: &DeliveryMember,
    measured: &DeliveryMember, bad_link: &DeliveryMember,
)
    requires
        allocated matches DeliveryMember::Allocated { id, namespace: stored }
            && id@ == stream@ && stored@ == namespace@,
        foreign matches DeliveryMember::Allocated { id, namespace: stored }
            && id@ == stream@ && stored@ != namespace@,
        measured matches DeliveryMember::Measured { schema, canonical_stream, canonical_source, key, expected_key, stream: id, source, metadata_id, metadata_source, namespace: stored }
            && schema == &Some(1i64) && *canonical_stream && *canonical_source
            && key@ == expected_key@ && id@ == stream@ && metadata_id@ == stream@
            && source@ == metadata_source@ && stored@ == namespace@,
        bad_link matches DeliveryMember::Measured { schema, canonical_stream, canonical_source, key, expected_key, stream: id, source, metadata_id, metadata_source, namespace: stored }
            && schema == &Some(1i64) && *canonical_stream && *canonical_source
            && key@ == expected_key@ && id@ == stream@ && metadata_id@ == stream@
            && source@ != metadata_source@ && stored@ == namespace@,
{
    let pending = delivery_visit(0, false, stream, namespace, None);
    let valid = delivery_visit(3_999, false, stream, namespace, Some(allocated));
    let overlap = delivery_visit(0, true, stream, namespace, Some(allocated));
    let expired = delivery_visit(4_000, false, stream, namespace, Some(allocated));
    let wrong = delivery_visit(0, false, stream, namespace, Some(foreign));
    let missing = delivery_visit(0, false, stream, namespace, Some(&DeliveryMember::Missing));
    let linked = delivery_visit(0, false, stream, namespace, Some(measured));
    let broken = delivery_visit(0, false, stream, namespace, Some(bad_link));
    assert(pending is ReadMember && valid is Visit && overlap is Skip && expired is EndTick && wrong is Skip && missing is Skip && linked is Visit && broken is Skip); // checks delivery_visit_rule as delivery_visit with delivery_sweep_client::check_delivery_visit in delivery_chooses_waiting_heads_and_first_inventory_audits
}

pub fn check_delivery_head() {
    let wait = delivery_head::<u64>(DeliveryPage::Waiting, 0, None);
    let audit = delivery_head::<u64>(DeliveryPage::Inventory, 0, None);
    let continuation = delivery_head::<u64>(DeliveryPage::Inventory, 32, None);
    let pending = delivery_head(DeliveryPage::Inventory, 0, Some(7u64));
    assert(wait is Skip && audit is Audit && continuation is Skip && pending == DeliveryRead::Pending(7u64)); // checks delivery_head_rule as delivery_head with delivery_sweep_client::check_delivery_head in delivery_chooses_waiting_heads_and_first_inventory_audits
}

pub fn check_delivery_step() {
    let accepted = EventDisposition::Accepted(7u64);
    let retry: EventDisposition<u64> = EventDisposition::Retry { delay: None, reason: "outcome_unknown" };
    let held: EventDisposition<u64> = EventDisposition::Hold("invalid_response");
    let forbidden: EventDisposition<u64> = EventDisposition::ProducerForbidden;
    let next = delivery_step(3_999, 31, 32, Some(&accepted), false, true);
    let expired = delivery_step(4_000, 1, 32, Some(&accepted), false, true);
    let capped = delivery_step(0, 32, 64, Some(&accepted), false, true);
    let limited = delivery_step(0, 1, 1, Some(&accepted), false, true);
    let stale = delivery_step(0, 1, 32, Some(&accepted), false, false);
    let audit = delivery_step(0, 1, 32, Some(&accepted), true, true);
    let delayed = delivery_step(0, 1, 32, Some(&retry), false, true);
    let stopped = delivery_step(0, 1, 32, Some(&held), false, true);
    let absent = delivery_step::<u64>(0, 0, 32, None, false, false);
    let blocked = delivery_step(0, 1, 32, Some(&forbidden), false, false);
    assert(next is NextEvent && expired is EndTick && capped is NextStream && limited is NextStream && stale is NextStream && audit is NextStream && delayed is NextStream && stopped is NextStream && absent is NextStream && blocked is EndTick); // checks delivery_step_rule as delivery_step with delivery_sweep_client::check_delivery_step in delivery_sweep_is_bounded_and_advances_only_on_new_receipts
}

}
