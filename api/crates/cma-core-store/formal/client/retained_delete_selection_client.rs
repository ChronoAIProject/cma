use cma_core_store::retained_delete_selection::{
    removed_agent_home, removed_agent_positions, retained_delete_fence, RemovedAgentMarker,
};
use vstd::prelude::*;

verus! {

pub fn exact_agent_home_refuses_surviving_slot_and_mismatched_home(
    slot: &str,
    home: &str,
    other: &str,
)
    requires home@ != other@,
{
    let exact = removed_agent_home(slot, slot, home, home, true, false);
    let survives = removed_agent_home(slot, slot, home, home, true, true);
    let wrong_home = removed_agent_home(slot, slot, other, home, true, false);
    assert(exact && !survives && !wrong_home); // checks removed_agent_home_result with retained_delete_selection_client::exact_agent_home_refuses_surviving_slot_and_mismatched_home in retained_delete_selection::tests::agent_home_requires_the_original_removed_slot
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
    let first = retained_delete_fence(27, None);
    let retry = retained_delete_fence(27, Some((33, true, false)));
    let next = retained_delete_fence(27, Some((33, false, true)));
    let foreign = retained_delete_fence(27, Some((33, false, false)));
    assert(first == Some(27));
    assert(retry == Some(33));
    assert(next == Some(34)); // checks retained_delete_fence_result with retained_delete_selection_client::same_boot_replays_and_only_next_boot_gets_a_new_fence in retained_delete_selection::tests::reserves_the_delete_fence_then_advances_between_boots
    assert(foreign == None);
}

}
