use cma_operation_runner::agent_ownership::member_turns::{
    admission_end, departure_wakes_next, lane_is_kept, lanes_are_full, member_is_free,
    member_is_local, member_is_named, member_needs_permit, named_member_filter, named_members, next_ticket, timing_is_recorded, turn_is_available,
    turn_state_after, uses_heartbeat_lane, waiter_is_live, write_priority, AdmissionEnd, Priority,
    TurnState, WaitingTickets, ticket_after,
};

verus! {

pub fn check_named_members() {
    proof {
        reveal_strlit("");
        reveal_strlit("peer");
        reveal_strlit("local");
    }
    let input = ["", "peer", "local", "peer", ""];
    let names = named_members(&input);
    let blank = ["", ""];
    let empty = named_members(&blank);
    let none = named_members(&[]);
    let leading = named_members(&["", "peer"]);
    let trailing = named_members(&["peer", ""]);
    let reversed = named_members(&["local", "", "peer"]);
    let ghost keep = named_member_filter();
    assert(!keep(input@[0]) && keep(input@[1]) && keep(input@[2]) && keep(input@[3]) && !keep(input@[4]));
    assert(input@.filter(keep) =~= seq![input@[1], input@[2], input@[3]]) by {
        reveal_with_fuel(Seq::filter, 6);
    }
    assert(blank@.filter(keep) =~= Seq::<&str>::empty()) by {
        reveal_with_fuel(Seq::filter, 3);
    }
    assert(names@ == seq![input@[1], input@[2], input@[3]] && empty@ == Seq::<&str>::empty()); // checks named_members_result with check_named_members in member_turns::every_named_member_survives_in_input_order
    assert(none@.len() == 0 && leading@ == seq!["peer"] && trailing@ == seq!["peer"]
        && reversed@ == seq!["local", "peer"]) by {
        reveal_with_fuel(Seq::filter, 4);
    }
}

pub fn check_member_turn_order() {
    let waiting = WaitingTickets { normal: Some(1), maintenance: Some(2), interrupt: Some(3) };
    let fresh = TurnState { interrupt_due: false, priority_turns: 0 };
    let first = next_ticket(&waiting, &fresh);
    let due = next_ticket(&waiting, &TurnState { interrupt_due: true, ..fresh });
    let capped = next_ticket(&waiting, &TurnState { interrupt_due: true, priority_turns: 2 });
    let stop = next_ticket(&WaitingTickets { maintenance: None, ..waiting }, &fresh);
    assert(first == Some(2u64) && due == Some(3u64) && capped == Some(1u64) && stop == Some(3u64)); // checks next_ticket_result with check_member_turn_order in member_turns::each_class_gets_its_turn
    let nobody = next_ticket(&WaitingTickets { normal: None, maintenance: None, interrupt: None }, &fresh);
    assert(nobody is None);
}

pub fn check_member_turn_grant() {
    let second = ticket_after(1);
    let restarted = ticket_after(u64::MAX);
    assert(second == 2 && restarted == 0); // checks ticket_after_result with check_member_turn_grant in member_turns::arrival_numbers_rise_and_restart
    let free = member_is_free(false);
    let busy = member_is_free(true);
    assert(free && !busy); // checks member_free_result with check_member_turn_grant in member_turns::only_the_selected_ticket_takes_a_free_member
    let mine = turn_is_available(false, Some(7), 7);
    let held = turn_is_available(true, Some(7), 7);
    let other = turn_is_available(false, Some(8), 7);
    assert(mine && !held && !other); // checks turn_available_result with check_member_turn_grant in member_turns::only_the_selected_ticket_takes_a_free_member
    let after = turn_state_after(Some(Priority::Maintenance), 1, 1, 1);
    let idle = turn_state_after(Some(Priority::Maintenance), 0, 0, 1);
    let normal = turn_state_after(None, 1, 1, 1);
    assert(after.interrupt_due && !idle.interrupt_due && !normal.interrupt_due);
    assert(after.priority_turns == 2 && idle.priority_turns == 0 && normal.priority_turns == 0); // checks turn_state_result with check_member_turn_grant in member_turns::a_turn_leaves_the_fairness_state
}

pub fn check_member_departure() {
    let live = waiter_is_live(1);
    let ended = waiter_is_live(0);
    assert(live && !ended); // checks waiter_live_result with check_member_departure in member_turns::a_deadline_ends_the_wait
    let selected = departure_wakes_next(false, 5, Some(7), 7);
    let expired = departure_wakes_next(false, 0, Some(8), 7);
    let busy = departure_wakes_next(true, 0, Some(7), 7);
    let queued = departure_wakes_next(false, 5, Some(8), 7);
    assert(selected && expired && !busy && !queued); // checks departure_wakes_result with check_member_departure in member_turns::a_departure_wakes_only_when_the_turn_was_its_own
    let recorded = timing_is_recorded(true);
    let silent = timing_is_recorded(false);
    assert(recorded && !silent); // checks timing_recorded_result with check_member_departure in member_turns::an_admission_is_recorded_only_while_its_debug_target_is_on
    let released = admission_end(Some(3), 0);
    let deadline = admission_end(None, 0);
    let cancelled = admission_end(None, 1);
    assert(released is Released && deadline is QueueDeadline && cancelled is QueueCancelled); // checks admission_end_result with check_member_departure in member_turns::an_admission_ends_released_expired_or_cancelled
}

pub fn check_member_write_priority() {
    proof {
        reveal_strlit("heartbeat");
        reveal_strlit("drain");
        reveal_strlit("renew");
        reveal_strlit("renew_batch");
        reveal_strlit("renew_lifecycle");
        reveal_strlit("agent_interrupt");
        reveal_strlit("acquire");
        assert("acquire"@.len() == 7);
        assert("agent_interrupt"@.len() == 15 && "renew_lifecycle"@.len() == 15);
        assert("agent_interrupt"@[0] == 'a' && "renew_lifecycle"@[0] == 'r');
    }
    let renew = write_priority("renew_batch");
    let stop = write_priority("agent_interrupt");
    let acquire = write_priority("acquire");
    assert(renew == Some(Priority::Maintenance) && stop == Some(Priority::Interrupt) && acquire is None); // checks write_priority_result with check_member_write_priority in member_turns::operations_keep_their_class
}

pub fn check_member_lanes() {
    proof {
        reveal_strlit("heartbeat");
        reveal_strlit("renew");
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
        assert("renew"@.len() == 5 && "heartbeat"@.len() == 9);
    }
    let own = uses_heartbeat_lane("heartbeat", "a", "a");
    let foreign = uses_heartbeat_lane("heartbeat", "b", "a");
    let renew = uses_heartbeat_lane("renew", "a", "a");
    assert(own && !foreign && !renew); // checks heartbeat_lane_result with check_member_lanes in member_turns::only_the_local_heartbeat_leaves_the_lane
    let full = lanes_are_full(64);
    let room = lanes_are_full(63);
    assert(full && !room); // checks lanes_full_result with check_member_lanes in member_turns::a_full_cache_drops_idle_foreign_lanes
    let local = lane_is_kept("a", "a", 1);
    let shared = lane_is_kept("b", "a", 2);
    let unused = lane_is_kept("b", "a", 1);
    assert(local && shared && !unused); // checks lane_kept_result with check_member_lanes in member_turns::a_full_cache_drops_idle_foreign_lanes
    let named = member_is_named("a");
    let unnamed = member_is_named("");
    assert(named && !unnamed); // checks member_named_result with check_member_lanes in member_turns::a_local_effect_names_this_process
    let gated = member_needs_permit("a", Some("b"));
    let nameless = member_needs_permit("", Some("b"));
    let disabled = member_needs_permit("a", None);
    assert(gated && !nameless && !disabled); // checks member_permit_result with check_member_lanes in member_turns::a_write_needs_a_permit_only_with_a_gate_and_a_member
    let mine = member_is_local("a", Some("a"));
    let other = member_is_local("b", Some("a"));
    let anonymous = member_is_local("", Some(""));
    let ungated = member_is_local("a", None);
    assert(mine && !other && !anonymous && !ungated); // checks local_member_result with check_member_lanes in member_turns::a_local_effect_names_this_process
}

}
