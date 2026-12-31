//! Period layout, identity, counter aggregation and ordered batch rules.

use crate::budget::PLATFORM_COUNTER_COUNT;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_period_storage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BUDGET_PERIOD_COUNTER_LAYOUT: i32 = 1;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BudgetPeriodLayoutField {
    Missing,
    Int32(i32),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(distributed =>
    ensures budget_period_layout_rule(field, distributed)
))]
pub fn budget_period_layout(field: BudgetPeriodLayoutField) -> Option<bool> {
    match field {
        BudgetPeriodLayoutField::Missing => Some(false),
        BudgetPeriodLayoutField::Int32(value) if value == BUDGET_PERIOD_COUNTER_LAYOUT => {
            Some(true)
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_period_encoded_root_balances_rule(distributed, spent, reserved, result)
))]
pub fn budget_period_encoded_root_balances(
    distributed: bool,
    spent: u64,
    reserved: u64,
) -> (u64, u64) {
    if distributed {
        (0, 0)
    } else {
        (spent, reserved)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures budget_period_root_identity_rule(expected, actual, distributed, spent, reserved, admitted)
))]
pub fn budget_period_root_identity(
    expected: &str,
    actual: Option<&str>,
    distributed: bool,
    spent: u64,
    reserved: u64,
) -> bool {
    let Some(actual) = actual else { return false };
    actual == expected && (!distributed || spent == 0 && reserved == 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetPeriodBatchRoot {
    Missing,
    Corrupt,
    Found(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures budget_period_batch_root_rule(ids@, root, found)
))]
pub fn budget_period_batch_root(ids: &[Option<&str>], root: &str) -> BudgetPeriodBatchRoot {
    if ids.is_empty() {
        return BudgetPeriodBatchRoot::Missing;
    }
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= index <= ids.len(), !ids.is_empty(),
            forall |i: int| 0 <= i < index ==> !budget_period_root_id_matches(#[trigger] ids@[i], root),
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        if let Some(id) = ids[index] {
            if id == root {
                return BudgetPeriodBatchRoot::Found(index);
            }
        }
        index += 1;
    }
    BudgetPeriodBatchRoot::Corrupt
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BudgetPeriodShardBalance {
    pub shard: u16,
    pub spent: u64,
    pub reserved: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_period_totals_rule(rows@, result)
))]
pub fn budget_period_counter_totals(rows: &[BudgetPeriodShardBalance]) -> Option<(u64, u64)> {
    if rows.len() != PLATFORM_COUNTER_COUNT as usize {
        return None;
    }
    let mut index = 0;
    let mut spent = 0u64;
    let mut reserved = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(), rows.len() == PLATFORM_COUNTER_COUNT,
            forall |i: int| 0 <= i < index ==> (#[trigger] rows@[i]).shard == i,
            spent as int == budget_period_total(rows@.take(index as int), true),
            reserved as int == budget_period_total(rows@.take(index as int), false),
            forall |end: int| 0 <= end <= index ==> #[trigger] budget_period_prefix_fits(rows@, end),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if usize::from(row.shard) != index {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(rows@[index as int].shard != index); }
            return None;
        }
        let next_spent = spent as u128 + row.spent as u128;
        let next_reserved = reserved as u128 + row.reserved as u128;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = rows@.take(index as int + 1);
            assert(prefix.drop_last() =~= rows@.take(index as int));
            assert(prefix.last() == rows@[index as int]);
            reveal_with_fuel(budget_period_total, 2);
            assert(budget_period_total(prefix, true) == next_spent as int);
            assert(budget_period_total(prefix, false) == next_reserved as int);
        }
        if next_spent > i64::MAX as u128 || next_reserved > i64::MAX as u128 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!budget_period_prefix_fits(rows@, index as int + 1)); }
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(budget_period_prefix_fits(rows@, index as int + 1));
            assert forall |end: int| 0 <= end <= index as int + 1 implies
                #[trigger] budget_period_prefix_fits(rows@, end) by {
                if end <= index {
                    assert(budget_period_prefix_fits(rows@, end));
                }
            }
        }
        spent = next_spent as u64;
        reserved = next_reserved as u64;
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rows@.take(index as int) =~= rows@);
        assert(budget_period_has_all_shards(rows@));
        assert(budget_period_prefix_totals_fit(rows@));
    }
    Some((spent, reserved))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_period_batch_tail_rule(distributed, remaining, result)
))]
pub fn budget_period_batch_tail(distributed: bool, remaining: usize) -> Option<bool> {
    if distributed {
        Some(true)
    } else if remaining == 0 {
        Some(false)
    } else {
        None
    }
}
