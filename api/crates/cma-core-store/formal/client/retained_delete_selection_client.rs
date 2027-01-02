use cma_core_store::retained_delete_selection::{
    removed_agent_evidence, removed_agent_home, removed_agent_positions, retained_delete_fence,
    retained_stop_dispatch, retained_stop_readback, retained_stop_reservation, stop_marked_positions,
    valid_markers, RemovedAgentLineage, RemovedAgentMarker, RetainedStopDeadline,
    RetainedStopReservation, StopReceiver,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn proceeds_only_on_an_exact_dispatch() {
    let accepted = retained_stop_readback(true);
    let refused = retained_stop_readback(false);
    assert(accepted is Ok && refused is Err); // checks retained_stop_readback_result with retained_delete_selection_client::proceeds_only_on_an_exact_dispatch in retained_delete_selection::tests::refuses_a_dispatch_without_exact_readback
}

pub fn reservation_skips_only_a_valid_empty_selection() {
    let missing = retained_stop_reservation::<u64>(None);
    let mut no_targets = Vec::new();
    no_targets.push(RemovedAgentMarker::OtherDirectory);
    assert forall|index: int| 0 <= index < no_targets@.len() implies
        (#[trigger] no_targets@[index]) is OtherDirectory by { assert(index == 0); }
    assert(valid_markers(no_targets@, no_targets@.len() as int));
    assert(!stop_marked_positions(no_targets@));
    let ghost empty_markers = no_targets@;
    let absent = retained_stop_reservation(Some((17u64, no_targets)));
    proof {
        if let RetainedStopReservation::Reserve(_, positions) = &absent {
            assert(positions@.len() > 0);
            assert(positions@[0] < empty_markers.len());
            assert(empty_markers[positions@[0] as int] is DeletedAgent);
            assert(empty_markers[positions@[0] as int] is OtherDirectory);
        }
    }
    assert(absent is NoStops);
    let mut conflict = Vec::new();
    conflict.push(RemovedAgentMarker::DeletedAgent);
    conflict.push(RemovedAgentMarker::ConflictingAgent);
    assert(!valid_markers(conflict@, conflict@.len() as int)) by {
        if valid_markers(conflict@, conflict@.len() as int) {
            assert(!(conflict@[1] is ConflictingAgent));
        }
    }
    let refused = retained_stop_reservation(Some((17u64, conflict)));
    let mut target = Vec::new();
    target.push(RemovedAgentMarker::OtherDirectory);
    target.push(RemovedAgentMarker::DeletedAgent);
    assert forall|index: int| 0 <= index < target@.len() implies
        !(#[trigger] target@[index] is ConflictingAgent) by { assert(index == 0 || index == 1); }
    assert(valid_markers(target@, target@.len() as int));
    assert(stop_marked_positions(target@)) by {
        assert(0 <= 1 < target@.len() && target@[1] is DeletedAgent);
    }
    let ghost markers = target@;
    let selected = retained_stop_reservation(Some((29u64, target)));
    assert(missing is Conflict);
    assert(refused is Conflict);
    proof {
        if let RetainedStopReservation::Reserve(_, positions) = &selected {
            assert(positions@[0] < 2 && markers[positions@[0] as int] is DeletedAgent);
            assert(positions@[0] == 1);
        }
    }
    assert(selected matches RetainedStopReservation::Reserve(receiver, positions) && receiver == 29 && positions@.len() > 0 && positions@[0] == 1); // checks retained_stop_reservation_result with retained_delete_selection_client::reservation_skips_only_a_valid_empty_selection in retained_delete_selection::tests::reserves_only_a_nonempty_nonconflicting_selection_for_its_receiver
}

pub fn each_dispatch_uses_its_own_strict_deadline(admitted: i64) {
    let revive = retained_stop_dispatch(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, admitted);
    let target = retained_stop_dispatch(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 92);
    let anchor = retained_stop_dispatch(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, 93);
    let rollback_revive = retained_stop_dispatch(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 93);
    let delete = retained_stop_dispatch(MajorOpKind::DeleteAgent, OpExecPhase::Executing, 93);
    assert(revive is Some && target is Some && anchor is Some);
    let ghost revive = revive->Some_0;
    let ghost target = target->Some_0;
    let ghost anchor = anchor->Some_0;
    assert(revive.status@ == "reviving"@ && revive.field@ == "op_revive_dispatch"@
        && revive.payload is Revive && revive.deadline == RetainedStopDeadline::Admitted(admitted)
        && target.status@ == "rotating"@ && target.field@ == "op_image_update_target_dispatch"@
        && target.payload is ImageUpdate && target.deadline == RetainedStopDeadline::Admitted(92)
        && anchor.status@ == "rotating"@ && anchor.field@ == "op_image_update_anchor_dispatch"@
        && anchor.payload is ImageUpdate && (anchor.deadline matches RetainedStopDeadline::Stored(path)
            && path@ == "$op_image_update_rollback.deadline_at_ms"@));
    assert(rollback_revive is None && delete is None);
    assert(revive.comparison@ == "$lt"@ && target.comparison@ == "$lt"@ && anchor.comparison@ == "$lt"@); // checks retained_stop_dispatch_result with retained_delete_selection_client::each_dispatch_uses_its_own_strict_deadline in retained_delete_selection::tests::selects_the_exact_reopen_dispatch_and_strict_deadline
}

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
