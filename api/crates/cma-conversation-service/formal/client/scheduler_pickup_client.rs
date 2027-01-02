use cma_conversation_service::scheduler_pickup::{
    control_capacity, control_poll_allowed, pickup_owner_scope, queue_backoff_pending, queue_id_available,
    queue_reconcile_lookup, PickupOwnerScope,
};
use vstd::prelude::*;

verus! {

pub fn check_control_capacity(active: usize, concurrency: usize, count: usize) {
    let odd_limit = control_capacity(5, 5, Some(1));
    assert(odd_limit); // checks control_capacity_rule with check_control_capacity in scheduler_pickup::control_capacity_preserves_ordinary_room_and_half_limit
    let exhausted = control_capacity(5, 5, Some(2));
    let ordinary = control_capacity(4, 5, None);
    let unknown = control_capacity(5, 5, None);
    assert(!exhausted && ordinary && !unknown);
    let allowed = control_capacity(active, concurrency, Some(count));
    assert(allowed && active >= concurrency ==> 2 * (count as int + 1) <= concurrency as int);
}

pub fn check_control_poll(has_capacity: bool, queued: bool, pending: bool) {
    let idle = control_poll_allowed(true, false, false);
    assert(idle); // checks control_poll_rule with check_control_poll in scheduler_pickup::dedicated_pickup_only_uses_an_idle_control_lane
    let full = control_poll_allowed(false, false, false);
    let waiting = control_poll_allowed(true, true, false);
    let running = control_poll_allowed(true, false, true);
    assert(!full && !waiting && !running);
    let allowed = control_poll_allowed(has_capacity, queued, pending);
    assert(allowed ==> has_capacity && !queued && !pending);
}

pub fn check_pickup_owner_scope() {
    let mut owners = Vec::new();
    owners.push(17u64);
    owners.push(31u64);
    let scoped = pickup_owner_scope(Some(Ok(owners)));
    assert(scoped matches PickupOwnerScope::Current(ids) && ids@ == seq![17u64, 31u64]); // checks pickup_owner_scope_rule with check_pickup_owner_scope in scheduler_pickup::coordinated_pickup_requires_and_keeps_the_current_owners
    let standalone = pickup_owner_scope::<u64>(None);
    let unready = pickup_owner_scope::<u64>(Some(Err(())));
    let empty = pickup_owner_scope(Some(Ok(Vec::<u64>::new())));
    assert(standalone is Unscoped);
    assert(unready is Unavailable && empty is Unavailable);
}

pub fn check_queue_id_available(queued: bool, active: bool) {
    let missing = queue_id_available(false, false);
    assert(missing); // checks queue_id_available_rule with check_queue_id_available in scheduler_pickup::enqueue_preserves_page_order_and_the_original_queue_snapshot
    let queued_duplicate = queue_id_available(true, false);
    let active_duplicate = queue_id_available(false, true);
    assert(!queued_duplicate && !active_duplicate);
    let allowed = queue_id_available(queued, active);
    assert(allowed ==> !queued && !active);
}

pub fn check_queue_backoff_pending(remaining: Option<u128>) {
    let one_nanosecond = queue_backoff_pending(Some(1));
    assert(one_nanosecond); // checks queue_backoff_pending_rule with check_queue_backoff_pending in scheduler_pickup::enqueue_preserves_page_order_and_the_original_queue_snapshot
    let equal = queue_backoff_pending(Some(0));
    let no_deadline = queue_backoff_pending(None);
    assert(!equal && !no_deadline);
    let waiting = queue_backoff_pending(remaining);
    assert(waiting ==> (remaining matches Some(nanos) && nanos > 0));
}

pub fn check_queue_reconcile_lookup(dispatched: bool, current: bool, streaming: bool) {
    let streaming_dispatched = queue_reconcile_lookup(true, false, true);
    assert(streaming_dispatched); // checks queue_reconcile_lookup_rule with check_queue_reconcile_lookup in scheduler_pickup::enqueue_preserves_page_order_and_the_original_queue_snapshot
    let not_dispatched = queue_reconcile_lookup(false, true, true);
    let no_hint = queue_reconcile_lookup(true, false, false);
    let current_dispatched = queue_reconcile_lookup(true, true, false);
    assert(!not_dispatched && !no_hint && current_dispatched);
    let lookup = queue_reconcile_lookup(dispatched, current, streaming);
    assert(lookup ==> dispatched && (current || streaming));
}

pub fn pickup_does_not_drop_a_later_current_owner() {
    use cma_conversation_service::scheduler_pickup::pickup_current_authorities;
    proof { reveal_with_fuel(Seq::filter, 4); }
    let observed = vec![Some(17u64), None, Some(31u64)];
    let scope = pickup_current_authorities(Some(Ok(observed)));
    let missing = pickup_current_authorities::<u64>(None);
    let empty = pickup_current_authorities(Some(Ok(vec![None::<u64>])));
    let ghost exact = &scope matches PickupOwnerScope::Current(actual) && actual@ =~= seq![17u64, 31u64];
    assert(exact && missing is Unscoped && empty is Unavailable); // checks pickup_current_authorities_rule with scheduler_pickup_client::pickup_does_not_drop_a_later_current_owner in scheduler_pickup::pickup_does_not_drop_a_later_current_owner
}

}
