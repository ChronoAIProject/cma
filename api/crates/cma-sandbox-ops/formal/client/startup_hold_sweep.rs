use cma_sandbox_ops::agent_worker::startup_hold_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_hold_wake_deadline_rule(permit: Option<u64>, probe: i128, reselect: i128, search: i128) {
    let wake = hold_wake_deadline(ProbeDeadlines::Closed { permit, probe, reselect, search });
    assert((wake.is_none() <==> permit.is_some()) && (wake == Some(ProbeDeadline::Search) <==> permit.is_none() && search >= probe && search >= reselect)); // checks hold_wake_deadline_rule with startup_hold_sweep::check_hold_wake_deadline_rule in startup_hold_sweep::wake_and_closed_count_follow_entry_state
    let ready = hold_wake_deadline(ProbeDeadlines::Closed { permit: None, probe: 7, reselect: 8, search: 9 });
    assert(ready == Some(ProbeDeadline::Search));
    let reserved = hold_wake_deadline(ProbeDeadlines::Closed { permit: Some(2), probe: 7, reselect: 8, search: 9 });
    assert(reserved.is_none());
    let resuming = hold_wake_deadline(ProbeDeadlines::Resuming);
    assert(resuming.is_none());
}

pub fn check_count_closed_holds_rule(closed: &[bool]) {
    let total = count_closed_holds(closed);
    assert(total <= closed.len()); // checks count_closed_holds_rule with startup_hold_sweep::check_count_closed_holds_rule in startup_hold_sweep::wake_and_closed_count_follow_entry_state
    proof { reveal_with_fuel(closed_count, 5); }
    let count = count_closed_holds(&[true, false, true]);
    assert(count == 2);
    let empty = count_closed_holds(&[]);
    assert(empty == 0);
    let resuming = count_closed_holds(&[false]);
    assert(resuming == 0);
}

pub fn check_closed_hold_exclusions_rule(closed: &[bool]) {
    let selected = closed_hold_exclusions(closed);
    assert(forall|i: usize| (i as int) < closed@.len() ==> (#[trigger] selected@.contains(i) <==> closed@[i as int])); // checks closed_hold_exclusions_rule with startup_hold_sweep::check_closed_hold_exclusions_rule in startup_hold_sweep::discovery_excludes_reserved_closed_holds_but_not_resuming_holds
    assert forall|position: int| 0 <= position < selected@.len() implies
        0 <= #[trigger] selected@[position] < closed@.len() && closed@[selected@[position] as int] by {};

    // Both entries have no probe wake. The first retains Closed with a permit;
    // the second has already moved to Resuming.
    let mixed: &[bool] = &[true, false];
    let selected = closed_hold_exclusions(mixed);
    proof {
        assert(mixed@ =~= seq![true, false]);
        assert(mixed@.len() == 2 && mixed@[0] && !mixed@[1]);
        assert((selected@.contains(0usize) <==> mixed@[0])
            && (selected@.contains(1usize) <==> mixed@[1]));
        assert(selected@.contains(0usize) && !selected@.contains(1usize));
    }
    assert(selected@.contains(0) && !selected@.contains(1));
}

pub fn check_first_hold_deadline_rule(floor: i128, ceiling: i128) {
    let deadlines: &[Option<i128>] = &[Some(floor), Some(floor)];
    let result = first_hold_deadline(deadlines, Some(ceiling), None);
    proof {
        assert(deadlines@ =~= seq![Some(floor), Some(floor)]);
        if floor <= ceiling {
            assert(deadline_eligible(deadlines@, 0, Some(ceiling), None));
            if let Some(index) = result {
                assert(deadline_precedes(deadlines@, index as int, 0));
            }
        }
    }
    assert((floor <= ceiling ==> result == Some(0)) && (floor > ceiling ==> result.is_none())); // checks first_hold_deadline_rule with startup_hold_sweep::check_first_hold_deadline_rule in startup_hold_sweep::discovery_uses_earliest_unreserved_due_wake
    let one: &[Option<i128>] = &[None, Some(5)];
    let equal = first_hold_deadline(one, Some(5), None);
    proof {
        assert(one@ =~= seq![None, Some(5i128)]);
        assert(deadline_eligible(one@, 1, Some(5), None));
    }
    assert(equal == Some(1));
    let future = first_hold_deadline(one, Some(4), None);
    assert(future.is_none());
}

pub fn check_hold_refresh_selection_rule(deadlines: &[Option<i128>], now: i128) {
    let selected = select_hold_refreshes(deadlines, now);
    assert(selected@.len() <= 8); // checks hold_refresh_selection_rule with startup_hold_sweep::check_hold_refresh_selection_rule in startup_hold_sweep::refresh_uses_deadline_order_and_the_eight_entry_cap
    let one: &[Option<i128>] = &[Some(3)];
    let due = select_hold_refreshes(one, 3);
    proof {
        assert(one@ =~= seq![Some(3i128)]);
        assert(deadline_eligible(one@, 0, Some(3), None));
        if due@.len() != 0 {
            assert(due@.take(0) =~= Seq::<usize>::empty());
            assert(first_hold_deadline_rule(
                one@, Some(3), refresh_after(one@, due@.take(0)), Some(due@[0])));
            if due@.len() > 1 {
                assert(due@.take(1) =~= seq![0usize]);
                assert(first_hold_deadline_rule(
                    one@, Some(3), refresh_after(one@, due@.take(1)), Some(due@[1])));
            }
        }
    }
    assert(due@ == seq![0usize]);
    let future = select_hold_refreshes(one, 2);
    proof {
        if future@.len() > 0 {
            assert(future@.take(0) =~= Seq::<usize>::empty());
            assert(first_hold_deadline_rule(
                one@, Some(2), refresh_after(one@, future@.take(0)), Some(future@[0])));
        }
    }
    assert(future@.len() == 0);
}

pub fn check_hold_offset_rule(seconds: u64, nanos: u32, before: bool) {
    let actual = signed_hold_offset(seconds, nanos, before);
    assert(if before { actual as int == -(seconds as int * 1_000_000_000 + nanos as int) } else { actual as int == seconds as int * 1_000_000_000 + nanos as int }); // checks hold_offset_rule with startup_hold_sweep::check_hold_offset_rule in startup_hold_sweep::discovery_uses_earliest_unreserved_due_wake
    let equal = signed_hold_offset(0, 0, false);
    assert(equal == 0);
    let past = signed_hold_offset(1, 7, true);
    assert(past == -1_000_000_007);
}

}
