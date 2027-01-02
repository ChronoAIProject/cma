use cma_core_store::retained_delete_selection::{
    removed_agent_evidence, removed_agent_home, removed_agent_positions, retained_delete_fence,
    RemovedAgentLineage, RemovedAgentMarker, StopReceiver,
};
use vstd::prelude::*;

verus! {

pub fn exact_agent_home_refuses_last_roster_slot_and_mismatched_identity(
    roster: &[&str],
    slot: &str,
    different_slot: &str,
    home: &str,
    other: &str,
)
    requires
        roster@.len() == 3,
        roster@[0]@ != slot@,
        roster@[1]@ != slot@,
        roster@[2]@ == slot@,
        different_slot@ != slot@,
        home@ != other@,
{
    let component = Some(Some(slot));
    let exact = removed_agent_home(component, slot, home, home, true, &[]);
    let survives = removed_agent_home(component, slot, home, home, true, roster);
    let wrong_slot = removed_agent_home(component, different_slot, home, home, true, &[]);
    let wrong_home = removed_agent_home(component, slot, other, home, true, &[]);
    assert(exact is DeletedAgent && survives is ConflictingAgent && wrong_slot is ConflictingAgent && wrong_home is ConflictingAgent); // checks removed_agent_home_result with retained_delete_selection_client::exact_agent_home_refuses_last_roster_slot_and_mismatched_identity in retained_delete_selection::tests::agent_home_requires_the_original_removed_slot
}

pub fn exact_agent_delete_refuses_foreign_parent_and_non_earlier_pause() {
    let exact = RemovedAgentLineage {slot: "agt", sandbox: "sbx", owner: "owner", workspace: "wks", worktree: "wkt"};
    let before = removed_agent_evidence(exact, "agt", ("sbx", "owner"),
        Some(("wks", "sbx", "owner")), Some(("wkt", "wks", "sbx", "owner")), true, Some("offline"), Some(5), 6);
    let regressed = removed_agent_evidence(
        RemovedAgentLineage {slot: "agt", sandbox: "sbx", owner: "owner", workspace: "wks", worktree: "wkt"},
        "agt", ("sbx", "owner"), Some(("wks", "sbx", "owner")), Some(("wkt", "wks", "sbx", "owner")),
        true, Some("offline"), Some(6), 6);
    let foreign = removed_agent_evidence(
        RemovedAgentLineage {slot: "agt", sandbox: "sbx", owner: "owner", workspace: "wks", worktree: "wkt"},
        "agt", ("sbx", "owner"), Some(("wks", "foreign", "owner")), Some(("wkt", "wks", "sbx", "owner")),
        true, Some("offline"), Some(5), 6);
    assert(before is DeletedAgent && regressed is ConflictingAgent && foreign is ConflictingAgent); // checks removed_agent_evidence_result with retained_delete_selection_client::exact_agent_delete_refuses_foreign_parent_and_non_earlier_pause in retained_delete_selection::tests::agent_delete_requires_the_original_parents_and_an_earlier_pause_fence
}

pub fn selects_original_positions_of_every_removed_agent(input: &[RemovedAgentMarker])
    requires
        input@.len() == 5,
        input@[0] is OtherDirectory,
        input@[1] is DeletedAgent,
        input@[2] is OtherDirectory,
        input@[3] is DeletedAgent,
        input@[4] is OtherDirectory,
{
    let selected = removed_agent_positions(input);
    assert(selected is Some); // checks selected_removed_agents with retained_delete_selection_client::selects_original_positions_of_every_removed_agent in retained_delete_selection::tests::selects_all_removed_agent_positions_or_refuses_the_batch
    let ghost positions = selected->Some_0@;
    proof {
        let first = choose|rank: int| 0 <= rank < positions.len() && #[trigger] positions[rank] == 1;
        let second = choose|rank: int| 0 <= rank < positions.len() && #[trigger] positions[rank] == 3;
        assert forall|rank: int| 0 <= rank < positions.len() implies
            (#[trigger] positions[rank]) == 1 || positions[rank] == 3
        by {
            assert(0 <= positions[rank] < 5);
            assert(input@[positions[rank] as int] is DeletedAgent);
        }
        if first != 0 {
            assert(positions[0] < positions[first]);
        }
        assert(first == 0);
        if second > 1 {
            assert(positions[first] < positions[1]);
            assert(positions[1] < positions[second]);
        }
        assert(second == 1);
        if positions.len() > 2 {
            assert(positions[second] < positions[2]);
        }
        assert(positions.len() == 2);
        assert(positions =~= seq![1usize, 3usize]);
    }
}

pub fn late_conflicting_agent_refuses_the_entire_batch(input: &[RemovedAgentMarker])
    requires
        input@.len() == 3,
        input@[0] is DeletedAgent,
        input@[1] is OtherDirectory,
        input@[2] is ConflictingAgent,
{
    let selected = removed_agent_positions(input);
    assert(selected is None);
}

pub fn same_boot_replays_and_only_next_boot_gets_a_new_fence() {
    let old = StopReceiver {sandbox: "sbx", home: "home", boot: "one", generation: 8};
    let fresh = StopReceiver {sandbox: "sbx", home: "home", boot: "two", generation: 9};
    let foreign = StopReceiver {sandbox: "sbx", home: "other", boot: "two", generation: 9};
    let stale = StopReceiver {sandbox: "sbx", home: "home", boot: "two", generation: 7};
    let first = retained_delete_fence(27, None, old);
    let retry = retained_delete_fence(27, Some((33, old)), old);
    let next = retained_delete_fence(27, Some((33, old)), fresh);
    let wrong_home = retained_delete_fence(27, Some((33, old)), foreign);
    let stale_generation = retained_delete_fence(27, Some((33, old)), stale);
    assert(first == Some((27, true)));
    assert(retry == Some((33, false)));
    assert(next == Some((34, true)) && wrong_home == None && stale_generation == None); // checks retained_delete_fence_result with retained_delete_selection_client::same_boot_replays_and_only_next_boot_gets_a_new_fence in retained_delete_selection::tests::reserves_the_delete_fence_then_advances_between_boots
}

}
