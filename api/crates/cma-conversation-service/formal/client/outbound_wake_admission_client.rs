use cma_conversation_service::outbound_wake_admission::outbound_peer_wake;
use vstd::prelude::*;

verus! {

pub fn outbound_wake_observes_peers_only_with_total_capacity() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let peers = ["owner", "other", "owner"];
    proof {
        assert(peers@ =~= seq!["owner", "other", "owner"]);
        reveal_with_fuel(cma_conversation_service::reconcile_wake_policy::pending_peer_matches, 4);
    }
    let duplicate = outbound_peer_wake(true, 3, 3, None, "owner", 2);
    let total = outbound_peer_wake(false, 3, 3, None, "owner", 2);
    let unread = outbound_peer_wake(false, 3, 4, None, "owner", 2);
    let last = outbound_peer_wake(false, 3, 4, Some(&peers), "owner", 2);
    let room = outbound_peer_wake(false, 3, 4, Some(&peers), "other", 2);
    assert(duplicate is Coalesced && total is Full && unread is ObservePeers && last is Full && room is Insert); // checks outbound_peer_wake_rule with outbound_wake_admission_client::outbound_wake_observes_peers_only_with_total_capacity in outbound_wake_admission::outbound_wake_observes_peers_only_with_total_capacity
}
}
