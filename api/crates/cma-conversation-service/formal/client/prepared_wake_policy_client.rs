use cma_conversation_service::prepared_wake_policy::{prepared_bucket_owned, prepared_handoff_available, prepared_reply, prepared_wake_route, WakePlan, WakeRoute};
use vstd::prelude::*;

verus! {

pub fn check_prepared_handoff_available(held: usize) {
    let last = prepared_handoff_available(1023);
    let full = prepared_handoff_available(1024);
    assert(last && !full); // checks prepared_handoff_available_rule with check_prepared_handoff_available in prepared_wake_policy::prepared_handoff_refuses_at_exact_capacity
    let observed = prepared_handoff_available(held);
    assert(observed <==> held < 1024);
}

pub fn check_prepared_bucket_owned(owned: &[u16], bucket: u16, index: usize) {
    let named = prepared_bucket_owned(&[4, 6], 6);
    let foreign = prepared_bucket_owned(&[4, 6], 5);
    assert(named && !foreign); // checks prepared_bucket_owned_rule with check_prepared_bucket_owned in prepared_wake_policy::pickup_keeps_only_exact_bucket_membership
    let empty = prepared_bucket_owned(&[], 6);
    assert(!empty);
    let observed = prepared_bucket_owned(owned, bucket);
    if index < owned.len() && owned[index] == bucket {
        assert(observed);
    }
    if !observed {
        assert(forall|i: int| 0 <= i < owned@.len() ==> #[trigger] owned@[i] != bucket);
    }
}

pub fn check_prepared_wake_route(peer: u64) {
    let direct = prepared_wake_route(WakeRoute::Peer(peer));
    let unresolved = prepared_wake_route::<u64>(WakeRoute::NoOwner);
    assert(direct == WakePlan::Forward(peer) && unresolved == WakePlan::Hold { notify: false, log_missing_owner: true }); // checks prepared_wake_route_rule with check_prepared_wake_route in prepared_wake_policy::prepared_route_keeps_exact_peer_and_local_disposition
    let local = prepared_wake_route::<u64>(WakeRoute::Local);
    let view = prepared_wake_route::<u64>(WakeRoute::NoCurrentView);
    let unrouted = prepared_wake_route::<u64>(WakeRoute::Unrouted);
    assert(local == WakePlan::Hold { notify: true, log_missing_owner: false } && view == WakePlan::Hold { notify: false, log_missing_owner: true } && unrouted == WakePlan::Hold { notify: false, log_missing_owner: false });
}

pub fn check_prepared_reply(status: u16) {
    let accepted = prepared_reply(204);
    let unsupported = prepared_reply(404);
    let backpressure = prepared_reply(429);
    assert(accepted is Accepted && unsupported is Unsupported && backpressure is Backpressure); // checks prepared_reply_rule with check_prepared_reply in prepared_wake_policy::prepared_receipt_replies_keep_distinct_retained_outcomes
    let refused = prepared_reply(200);
    assert(refused is Refused);
    let actual = prepared_reply(status);
    assert((actual is Accepted) <==> status == 204);
}

}
