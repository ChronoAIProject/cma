//! Calculate approval wait and deadlines from the original retained episodes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_approval_time_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedApprovalTiming {
    pub started: Option<i64>,
    pub expires: Option<i64>,
    pub ended: Option<i64>,
    pub resolved: bool,
}

// Rule — Select the earliest started unresolved approval in the original rows.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    ensures approval_waiting_since_rule(rows@, start)
))]
pub fn approval_waiting_since(rows: &[RetainedApprovalTiming]) -> Option<i64> {
    let mut earliest = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), earliest == approval_wait_prefix(rows@, index as nat),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if !row.resolved {
            earliest = earliest_approval_limit(earliest, row.started);
        }
        index += 1;
    }
    earliest
}

// Rule — Choose the earlier limit when two apply and preserve a single limit or absence.
#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures earliest_approval_limit_rule(left, right, limit)
))]
pub fn earliest_approval_limit(left: Option<i64>, right: Option<i64>) -> Option<i64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (value, None) | (None, value) => value,
    }
}

// Rule — Find the earliest per-episode deadline that its end did not reach or precede. A started row without an expiry is malformed.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline =>
    ensures approval_episode_deadline_rule(rows@, limit, deadline)
))]
pub fn approval_episode_deadline(
    rows: &[RetainedApprovalTiming],
    limit: i64,
) -> Option<Option<i64>> {
    let mut earliest = Some(None);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), earliest == approval_episode_prefix(rows@, limit, index as nat),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if let (Some(previous), Some(start)) = (earliest, row.started) {
            earliest = match row.expires {
                None => None,
                Some(expiry) => {
                    let deadline =
                        approval_saturating_time(start as i128 + limit as i128).min(expiry);
                    let active = match row.ended {
                        Some(end) => end > deadline,
                        None => true,
                    };
                    Some(if active {
                        earliest_approval_limit(previous, Some(deadline))
                    } else {
                        previous
                    })
                }
            };
        }
        index += 1;
    }
    earliest
}

pub type ApprovalInterval = (i64, i64);

// Rule — Keep every started episode exactly once in start/end order. An open end has the existing maximum timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered =>
    ensures ordered_approval_intervals_rule(rows@, ordered@)
))]
pub fn ordered_approval_intervals(rows: &[RetainedApprovalTiming]) -> Vec<ApprovalInterval> {
    let mut ordered = Vec::with_capacity(rows.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), ordered@ =~= approval_ordered_prefix(rows@, index as nat),
            approval_intervals_ordered(ordered@),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if let Some(start) = row.started {
            let end = row.ended.unwrap_or(i64::MAX);
            let interval = (start, end);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost before = ordered@; }
            let mut at = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant at <= ordered.len(), ordered@ == before,
                    forall |i: int| 0 <= i < at ==> approval_interval_le(#[trigger] ordered@[i], interval),
                decreases ordered.len() - at,
            ))]
            while at < ordered.len() && {
                let item: ApprovalInterval = ordered[at];
                item.0 < interval.0 || (item.0 == interval.0 && item.1 <= interval.1)
            } {
                at += 1;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(approval_insertion_at(before, interval, at as int));
                approval_insert_position_unique(before, interval, at as int);
                approval_insert_preserves_order(before, interval, at as int);
            }
            ordered.insert(at, interval);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(ordered@ =~= exact_approval_insert(before, interval));
            }
        }
        index += 1;
    }
    ordered
}

// Rule — Merge overlapping and touching episodes in order, keeping the larger end of each joined interval.
#[cfg_attr(verus_keep_ghost, verus_spec(union =>
    ensures approval_interval_union_rule(intervals@, union@)
))]
pub fn approval_interval_union(intervals: &[ApprovalInterval]) -> Vec<ApprovalInterval> {
    let mut union: Vec<ApprovalInterval> = Vec::with_capacity(intervals.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= intervals.len(), union@ =~= approval_union_prefix(intervals@, index as nat),
        decreases intervals.len() - index,
    ))]
    while index < intervals.len() {
        let (start, end) = intervals[index];
        if let Some(&(last_start, last_end)) = union.last() {
            if start <= last_end {
                union.pop();
                union.push((last_start, last_end.max(end)));
            } else {
                union.push((start, end));
            }
        } else {
            union.push((start, end));
        }
        index += 1;
    }
    union
}

// Rule — Charge each already merged interval once and exhaust at equality, using the retained saturating timestamp arithmetic.
#[cfg_attr(verus_keep_ghost, verus_spec(at =>
    requires forall |index: int| 0 <= index < intervals@.len()
        ==> (#[trigger] intervals@[index]).0 <= intervals@[index].1,
    ensures approval_budget_exhaustion_rule(intervals@, total, at)
))]
pub fn approval_budget_exhaustion(intervals: &[ApprovalInterval], total: i64) -> Option<i64> {
    let mut observed = ApprovalBudgetExhaustion::Remaining(total);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= intervals.len(), observed == approval_budget_prefix(intervals@, total, index as nat),
            forall |index: int| 0 <= index < intervals@.len()
                ==> (#[trigger] intervals@[index]).0 <= intervals@[index].1,
        decreases intervals.len() - index,
    ))]
    while index < intervals.len() {
        let (start, end) = intervals[index];
        observed = match observed {
            settled @ ApprovalBudgetExhaustion::Exhausted(_) => settled,
            ApprovalBudgetExhaustion::Remaining(remaining) => {
                let duration = approval_saturating_time(end as i128 - start as i128);
                if duration >= remaining {
                    ApprovalBudgetExhaustion::Exhausted(approval_saturating_time(
                        start as i128 + remaining as i128,
                    ))
                } else {
                    ApprovalBudgetExhaustion::Remaining(remaining - duration)
                }
            }
        };
        index += 1;
    }
    match observed {
        ApprovalBudgetExhaustion::Exhausted(at) => Some(at),
        ApprovalBudgetExhaustion::Remaining(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ApprovalBudgetExhaustion {
    Remaining(i64),
    Exhausted(i64),
}

// Rule — Keep timestamps in the signed 64-bit interval using the original saturating limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures approval_saturating_time_rule(value, result)
))]
pub fn approval_saturating_time(value: i128) -> i64 {
    if value < i64::MIN as i128 {
        i64::MIN
    } else if value > i64::MAX as i128 {
        i64::MAX
    } else {
        value as i64
    }
}
