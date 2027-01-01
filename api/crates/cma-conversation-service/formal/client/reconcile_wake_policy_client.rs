use cma_conversation_service::reconcile_wake_policy::{reconcile_admission, reconcile_peer_full, reconcile_wake_owner, relay_pending_peer_count};
use cma_conversation_service::reconcile_wake_policy::pending_peer_matches;
use vstd::prelude::*;

verus! {

pub fn check_reconcile_wake_owner(current: &str, local: &str, queued: &str) {
    proof {
        reveal_strlit("peer");
        reveal_strlit("local");
        reveal_strlit("new");
    }
    let local_destination = reconcile_wake_owner("local", "local", "local");
    let peer = reconcile_wake_owner("peer", "local", "peer");
    let changed = reconcile_wake_owner("new", "local", "peer");
    assert(local_destination is Local && peer is QueuedPeer && changed is Changed); // checks reconcile_wake_owner_rule with reconcile_wake_policy_client::check_reconcile_wake_owner in reconcile_wake_policy::reconcile_routes_only_to_the_current_local_or_exact_queued_owner
    let actual = reconcile_wake_owner(current, local, queued);
    assert((actual is QueuedPeer) <==> current@ != local@ && current@ == queued@);
}

pub fn check_reconcile_admission(pending: usize, recent: usize) {
    let duplicate = reconcile_admission(true, true, 128, 384, 128, 512);
    let limited = reconcile_admission(false, true, 128, 384, 128, 512);
    let full = reconcile_admission(false, false, 128, 0, 128, 512);
    assert(duplicate is Coalesced && limited is RateLimited && full is Full); // checks reconcile_admission_rule with reconcile_wake_policy_client::check_reconcile_admission in reconcile_wake_policy::reconcile_queue_preserves_duplicate_precedence_and_exact_caps
    let tracked_limit = reconcile_admission(false, false, 127, 385, 128, 512);
    let room = reconcile_admission(false, false, 127, 384, 128, 512);
    assert(tracked_limit is Full && room is CheckPeer);
    let actual = reconcile_admission(false, false, pending, recent, 128, 512);
    assert((actual is Full) <==> pending == 128 || (pending as int) + recent >= 512);
}

pub fn check_reconcile_peer_full(pending: usize, limit: usize) {
    let exact = reconcile_peer_full(16, 16);
    let higher = reconcile_peer_full(17, 16);
    assert(exact && !higher); // checks reconcile_peer_full_rule with reconcile_wake_policy_client::check_reconcile_peer_full in reconcile_wake_policy::reconcile_peer_gate_keeps_exact_equality
    let actual = reconcile_peer_full(pending, limit);
    assert(actual <==> pending == limit);
}

pub fn count_every_pending_key_for_the_exact_peer() {
    proof {
        reveal_strlit("a");
        reveal_strlit("A");
        reveal_strlit("b");
        reveal_with_fuel(pending_peer_matches, 6);
    }
    let interleaved = relay_pending_peer_count(&["b", "a", "A", "a"], "a");
    let first_only = relay_pending_peer_count(&["a", "b", "A"], "a");
    let absent = relay_pending_peer_count(&["b", "A"], "a");
    let empty = relay_pending_peer_count(&[], "a");
    assert(interleaved == 2 && first_only == 1 && absent == 0 && empty == 0); // checks relay_pending_peer_count_rule with reconcile_wake_policy_client::count_every_pending_key_for_the_exact_peer in reconcile_wake_policy::count_every_pending_key_for_the_exact_peer
}

}
