use cma_core_store::operation_rules::displaced_lease_rules::*;
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, OpExecPhase};
use vstd::prelude::*;

verus! {

fn only_an_owned_lease_with_a_stored_fence_is_released() {
    proof { reveal_strlit(""); reveal_strlit("a"); }
    let unowned = lease_release("", 7);
    let unreadable = lease_release("a", 0x8000_0000_0000_0000);
    let held = lease_release("a", 7);
    assert(unowned is Unowned && unreadable is Unreadable && held == LeaseRelease::Held { fence: 7 }); // checks agent_lease_release_rule with displaced_lease_rules_client::only_an_owned_lease_with_a_stored_fence_is_released in displaced_lease_rules::only_an_owned_lease_with_a_stored_fence_is_released
}

fn a_released_lease_has_already_ended() {
    let ended = ended_lease();
    assert(stored_end(ended, 5_000) == 4_000 && 0 < stored_end(ended, 2) < 2); // checks agent_lease_end_rule with displaced_lease_rules_client::a_released_lease_has_already_ended in displaced_lease_rules::a_released_lease_has_already_ended
}

fn an_executing_attempt_releases_its_rollback() {
    let executing = released_phases(OpExecPhase::Executing);
    let rollback = released_phases(OpExecPhase::FencingRollback);
    let ghost both = executing@.len() == 2 && executing@[0] is Executing && executing@[1] is FencingRollback;
    assert(both && rollback@.len() == 1 && rollback@[0] is FencingRollback); // checks released_phases_rule with displaced_lease_rules_client::an_executing_attempt_releases_its_rollback in displaced_lease_rules::a_release_names_the_whole_lease
}

fn a_release_ends_only_the_live_lease_it_names(lease: &LeaseObservation<'_>, Ghost(row): Ghost<LeaseRow>, Ghost(now_ms): Ghost<int>) {
    let held = held_lease("agent", lease, 7);
    assert(lease_selected(held, row, now_ms) ==> row.row == "agent"@ && row.owner == lease.owner@ && row.fence == 7 && now_ms < row.until_ms && (row.phase is Executing ==> lease.phase is Executing)); // checks displaced_lease_rule with displaced_lease_rules_client::a_release_ends_only_the_live_lease_it_names in displaced_lease_rules::a_release_names_the_whole_lease
}

}
