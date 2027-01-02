verus! {

pub open spec fn earliest_approval_spec(left: Option<i64>, right: Option<i64>) -> Option<i64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(if left <= right { left } else { right }),
        (value, None) | (None, value) => value,
    }
}

pub open spec fn earliest_approval_limit_rule(left: Option<i64>, right: Option<i64>, limit: Option<i64>) -> bool {
    limit == earliest_approval_spec(left, right)
}

pub open spec fn approval_wait_prefix(rows: Seq<RetainedApprovalTiming>, count: nat) -> Option<i64>
    decreases count,
{
    if count == 0 {
        None
    } else {
        let row = rows[(count - 1) as int];
        let previous = approval_wait_prefix(rows, (count - 1) as nat);
        earliest_approval_spec(previous, if row.resolved { None } else { row.started })
    }
}

pub open spec fn approval_waiting_since_rule(rows: Seq<RetainedApprovalTiming>, start: Option<i64>) -> bool {
    start == approval_wait_prefix(rows, rows.len())
}

pub open spec fn approval_saturated(value: int) -> i64 {
    if value < i64::MIN { i64::MIN }
    else if value > i64::MAX { i64::MAX }
    else { value as i64 }
}

pub open spec fn approval_episode_prefix(
    rows: Seq<RetainedApprovalTiming>, limit: i64, count: nat,
) -> Option<Option<i64>>
    decreases count,
{
    if count == 0 {
        Some(None)
    } else {
        let row = rows[(count - 1) as int];
        let prior = approval_episode_prefix(rows, limit, (count - 1) as nat);
        match (prior, row.started, row.expires) {
            (Some(previous), Some(start), Some(expires)) => {
                let limit = approval_saturated(start as int + limit as int);
                let deadline = if expires <= limit { expires } else { limit };
                let applies = row.ended is None || (row.ended matches Some(end) && end > deadline);
                Some(if applies { earliest_approval_spec(previous, Some(deadline)) } else { previous })
            },
            (Some(_), Some(_), None) => None,
            (previous, None, _) | (previous @ None, _, _) => previous,
        }
    }
}

pub open spec fn approval_episode_deadline_rule(
    rows: Seq<RetainedApprovalTiming>, limit: i64, deadline: Option<Option<i64>>,
) -> bool {
    deadline == approval_episode_prefix(rows, limit, rows.len())
}

pub open spec fn approval_interval_le(left: ApprovalInterval, right: ApprovalInterval) -> bool {
    left.0 < right.0 || (left.0 == right.0 && left.1 <= right.1)
}

pub open spec fn approval_intervals_ordered(intervals: Seq<ApprovalInterval>) -> bool {
    forall |i: int, j: int| 0 <= i < j < intervals.len()
        ==> approval_interval_le(#[trigger] intervals[i], #[trigger] intervals[j])
}

pub open spec fn approval_insertion_at(intervals: Seq<ApprovalInterval>, value: ApprovalInterval, at: int) -> bool {
    &&& 0 <= at <= intervals.len()
    &&& forall |i: int| 0 <= i < at ==> approval_interval_le(#[trigger] intervals[i], value)
    &&& at < intervals.len() ==> !approval_interval_le(intervals[at], value)
}

pub open spec fn exact_approval_insert(intervals: Seq<ApprovalInterval>, value: ApprovalInterval) -> Seq<ApprovalInterval> {
    let at = choose |i: int| approval_insertion_at(intervals, value, i);
    intervals.subrange(0, at).push(value) + intervals.subrange(at, intervals.len() as int)
}

pub proof fn approval_insert_position_unique(intervals: Seq<ApprovalInterval>, value: ApprovalInterval, at: int)
    requires approval_insertion_at(intervals, value, at)
    ensures (choose |i: int| approval_insertion_at(intervals, value, i)) == at
{
    let another = choose |i: int| approval_insertion_at(intervals, value, i);
    if another < at {
        assert(approval_interval_le(intervals[another], value));
    } else if at < another {
        assert(approval_interval_le(intervals[at], value));
    }
}

pub proof fn approval_insert_preserves_order(intervals: Seq<ApprovalInterval>, value: ApprovalInterval, at: int)
    requires approval_intervals_ordered(intervals), approval_insertion_at(intervals, value, at)
    ensures approval_intervals_ordered(exact_approval_insert(intervals, value))
{
    approval_insert_position_unique(intervals, value, at);
    let result = exact_approval_insert(intervals, value);
    assert forall |i: int, j: int| 0 <= i < j < result.len()
        implies approval_interval_le(#[trigger] result[i], #[trigger] result[j]) by {
        if i == at {
            assert(result[i] == value);
            assert(result[j] == intervals[j - 1]);
            if at < j - 1 {
                assert(approval_interval_le(intervals[at], intervals[j - 1]));
            }
        } else if j == at {
            assert(result[j] == value);
            assert(result[i] == intervals[i]);
        } else {
            let left = if i < at { i } else { i - 1 };
            let right = if j < at { j } else { j - 1 };
            assert(result[i] == intervals[left] && result[j] == intervals[right]);
            assert(approval_interval_le(intervals[left], intervals[right]));
        }
    }
}

pub open spec fn approval_ordered_prefix(rows: Seq<RetainedApprovalTiming>, count: nat) -> Seq<ApprovalInterval>
    decreases count,
{
    if count == 0 {
        Seq::empty()
    } else {
        let prior = approval_ordered_prefix(rows, (count - 1) as nat);
        let row = rows[(count - 1) as int];
        match row.started {
            None => prior,
            Some(start) => exact_approval_insert(prior, (start, match row.ended {
                None => i64::MAX,
                Some(end) => end,
            })),
        }
    }
}

pub open spec fn ordered_approval_intervals_rule(
    rows: Seq<RetainedApprovalTiming>, ordered: Seq<ApprovalInterval>,
) -> bool {
    ordered == approval_ordered_prefix(rows, rows.len()) && approval_intervals_ordered(ordered)
}

pub open spec fn approval_union_prefix(intervals: Seq<ApprovalInterval>, count: nat) -> Seq<ApprovalInterval>
    decreases count,
{
    if count == 0 {
        Seq::empty()
    } else {
        let prior = approval_union_prefix(intervals, (count - 1) as nat);
        let item = intervals[(count - 1) as int];
        if prior.len() > 0 && item.0 <= prior.last().1 {
            let last = prior.last();
            let end = if item.1 <= last.1 { last.1 } else { item.1 };
            prior.drop_last().push((last.0, end))
        } else {
            prior.push(item)
        }
    }
}

pub open spec fn approval_interval_union_rule(
    intervals: Seq<ApprovalInterval>, union: Seq<ApprovalInterval>,
) -> bool {
    union == approval_union_prefix(intervals, intervals.len())
}

pub open spec fn approval_budget_prefix(intervals: Seq<ApprovalInterval>, total: i64, count: nat) -> ApprovalBudgetExhaustion
    decreases count,
{
    if count == 0 {
        ApprovalBudgetExhaustion::Remaining(total)
    } else {
        match approval_budget_prefix(intervals, total, (count - 1) as nat) {
            ApprovalBudgetExhaustion::Remaining(remaining) => {
                let (start, end) = intervals[(count - 1) as int];
                let duration = approval_saturated(end as int - start as int);
                let next = remaining as int - duration as int;
                if duration >= remaining {
                    ApprovalBudgetExhaustion::Exhausted(approval_saturated(start as int + remaining as int))
                } else {
                    ApprovalBudgetExhaustion::Remaining(next as i64)
                }
            },
            settled => settled,
        }
    }
}

pub open spec fn approval_budget_exhaustion_rule(
    intervals: Seq<ApprovalInterval>, total: i64, at: Option<i64>,
) -> bool {
    match approval_budget_prefix(intervals, total, intervals.len()) {
        ApprovalBudgetExhaustion::Exhausted(timestamp) => at == Some(timestamp),
        ApprovalBudgetExhaustion::Remaining(_) => at is None,
    }
}


pub open spec fn approval_saturating_time_rule(value: i128, result: i64) -> bool {
    result == approval_saturated(value as int)
}

}
