use cma_conversation_service::reconcile_wake_policy::reconcile_wake_owner;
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
    assert(local_destination is Local && peer is QueuedPeer && changed is Changed); // checks reconcile_wake_owner_rule with check_reconcile_wake_owner in reconcile_wake_policy::reconcile_routes_only_to_the_current_local_or_exact_queued_owner
    let actual = reconcile_wake_owner(current, local, queued);
    assert((actual is QueuedPeer) <==> current@ != local@ && current@ == queued@);
}

}
