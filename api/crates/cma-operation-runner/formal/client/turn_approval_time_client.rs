use cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_approval_waiting_since() {
    let rows = [
        RetainedApprovalTiming { started: Some(2), expires: Some(30), ended: Some(4), resolved: true },
        RetainedApprovalTiming { started: Some(12), expires: Some(31), ended: None, resolved: false },
        RetainedApprovalTiming { started: Some(7), expires: Some(29), ended: None, resolved: false },
    ];
    let answer = approval_waiting_since(&rows);
    proof {
        reveal_with_fuel(approval_wait_prefix, 4);
    }
    assert(answer == Some(7)); // checks approval_waiting_since_rule with turn_approval_time_client::check_approval_waiting_since in fenced_timeout::turn_timeout_validation::approval_wait_and_episode_deadline_keep_their_exact_bounds
}

pub fn check_earliest_approval_limit(left: Option<i64>, right: Option<i64>) {
    let actual = earliest_approval_limit(left, right);
    let ghost expected = match (left, right) {
        (None, value) => value,
        (value, None) => value,
        (Some(a), Some(b)) => if a < b { Some(a) } else { Some(b) },
    };
    assert(actual == expected); // checks earliest_approval_limit_rule with turn_approval_time_client::check_earliest_approval_limit in fenced_timeout::turn_timeout_validation::approval_wait_and_episode_deadline_keep_their_exact_bounds
}

pub fn check_approval_episode_deadline() {
    let rows = [
        RetainedApprovalTiming { started: Some(2), expires: Some(5), ended: Some(5), resolved: true },
        RetainedApprovalTiming { started: Some(7), expires: Some(15), ended: None, resolved: false },
        RetainedApprovalTiming { started: Some(20), expires: Some(31), ended: Some(25), resolved: true },
    ];
    let candidate = approval_episode_deadline(&rows, 10);
    proof {
        reveal_with_fuel(approval_episode_prefix, 4);
    }
    assert(candidate == Some(Some(15))); // checks approval_episode_deadline_rule with turn_approval_time_client::check_approval_episode_deadline in fenced_timeout::turn_timeout_validation::approval_wait_and_episode_deadline_keep_their_exact_bounds
}

pub fn check_ordered_approval_intervals() {
    let rows = [
        RetainedApprovalTiming { started: Some(12), expires: Some(20), ended: None, resolved: false },
        RetainedApprovalTiming { started: Some(5), expires: Some(15), ended: Some(11), resolved: true },
        RetainedApprovalTiming { started: Some(5), expires: Some(10), ended: Some(7), resolved: true },
    ];
    let ordered = ordered_approval_intervals(&rows);
    proof {
        reveal_with_fuel(approval_ordered_prefix, 4);
        let original = rows@;
        let empty = Seq::<ApprovalInterval>::empty();
        assert(original.len() == 3 && approval_ordered_prefix(original, 0) == empty);
        assert(original[0].started == Some(12) && original[0].ended is None);
        lemma_insert_fits(empty, (12_i64, i64::MAX), 0);
        let first = seq![(12_i64, i64::MAX)];
        assert(approval_ordered_prefix(original, 1) =~= first);
        assert(original[1].started == Some(5) && original[1].ended == Some(11));
        lemma_insert_fits(first, (5_i64, 11_i64), 0);
        let second = seq![(5_i64, 11_i64), (12_i64, i64::MAX)];
        assert(approval_ordered_prefix(original, 2) =~= second);
        assert(original[2].started == Some(5) && original[2].ended == Some(7));
        lemma_insert_fits(second, (5_i64, 7_i64), 0);
        assert(approval_ordered_prefix(original, 3) =~= seq![(5_i64, 7_i64), (5_i64, 11_i64), (12_i64, i64::MAX)]);
    }
    assert(ordered@ =~= seq![(5_i64, 7_i64), (5_i64, 11_i64), (12_i64, i64::MAX)]); // checks ordered_approval_intervals_rule with turn_approval_time_client::check_ordered_approval_intervals in fenced_timeout::turn_timeout_validation::approval_intervals_preserve_order_and_charge_touching_spans_once
}

proof fn lemma_insert_fits(rows: Seq<ApprovalInterval>, item: ApprovalInterval, position: int)
    requires approval_insertion_at(rows, item, position)
    ensures exact_approval_insert(rows, item) =~= rows.subrange(0, position).push(item) + rows.subrange(position, rows.len() as int)
{
    approval_insert_position_unique(rows, item, position);
}

pub fn check_approval_interval_union() {
    let intervals = [(2_i64, 5_i64), (5_i64, 11_i64), (15_i64, 17_i64)];
    let union = approval_interval_union(&intervals);
    proof {
        reveal_with_fuel(approval_union_prefix, 4);
    }
    assert(union@ =~= seq![(2_i64, 11_i64), (15_i64, 17_i64)]); // checks approval_interval_union_rule with turn_approval_time_client::check_approval_interval_union in fenced_timeout::turn_timeout_validation::approval_intervals_preserve_order_and_charge_touching_spans_once
}

pub fn check_approval_budget_exhaustion() {
    let intervals = [(2_i64, 5_i64), (7_i64, 11_i64)];
    let exact = approval_budget_exhaustion(&intervals, 3);
    let later = approval_budget_exhaustion(&intervals, 4);
    let absent = approval_budget_exhaustion(&intervals, 8);
    proof {
        reveal_with_fuel(approval_budget_prefix, 3);
    }
    assert(exact == Some(5) && later == Some(8) && absent is None); // checks approval_budget_exhaustion_rule with turn_approval_time_client::check_approval_budget_exhaustion in fenced_timeout::turn_timeout_validation::approval_intervals_preserve_order_and_charge_touching_spans_once
}


pub fn check_approval_saturating_time(value: i128) {
    let result = approval_saturating_time(value);
    let ghost exact = if value < i64::MIN as i128 { result == i64::MIN }
        else if value > i64::MAX as i128 { result == i64::MAX }
        else { result as int == value as int };
    assert(exact); // checks approval_saturating_time_rule with turn_approval_time_client::check_approval_saturating_time in fenced_timeout::turn_timeout_validation::approval_intervals_preserve_order_and_charge_touching_spans_once
}

}
