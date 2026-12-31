use cma_core_store::agent_worker_store::displaced_lease::rules::*;
use vstd::prelude::*;

verus! {

fn only_an_owned_lease_with_a_stored_fence_is_released() {
    proof { reveal_strlit(""); reveal_strlit("a"); }
    let unowned = lease_release("", 7);
    let unreadable = lease_release("a", 0x8000_0000_0000_0000);
    let held = lease_release("a", 7);
    assert(unowned is Unowned && unreadable is Unreadable && held == LeaseRelease::Held { fence: 7 }); // checks agent_lease_release_rule with agent_displaced_lease_client::only_an_owned_lease_with_a_stored_fence_is_released in agent_displaced_lease::only_an_owned_lease_with_a_stored_fence_is_released
}

fn a_released_lease_has_already_ended() {
    let ended = ended_lease();
    assert(stored_end(ended, 5_000) == 4_000 && 0 < stored_end(ended, 2) < 2); // checks agent_lease_end_rule with agent_displaced_lease_client::a_released_lease_has_already_ended in agent_displaced_lease::a_released_lease_has_already_ended
}

}
