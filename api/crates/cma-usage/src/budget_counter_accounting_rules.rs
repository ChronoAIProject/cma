//! Conversion and accounting rules for platform budget partitions.

use crate::budget::PLATFORM_COUNTER_COUNT;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_counter_accounting_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(convert =>
    ensures budget_counter_conversion_rule(enabled, counters, convert)
))]
pub fn budget_counter_should_convert<T>(enabled: bool, counters: Option<T>) -> bool {
    enabled && counters.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(seed =>
    ensures budget_counter_seed_rule(spent, reserved, shard, seed)
))]
pub fn budget_counter_seed_balances(spent: u64, reserved: u64, shard: u16) -> (u64, u64) {
    if shard == 0 {
        (spent, reserved)
    } else {
        (0, 0)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures budget_counter_root_write_rule(shard, metadata_changed, write)
))]
pub fn budget_counter_reservation_writes_root(shard: Option<u16>, metadata_changed: bool) -> bool {
    shard.is_none() || metadata_changed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BudgetCounterMirror {
    Ignore,
    RejectUnboundShard,
    Period(u64),
    Shard(u64, u16),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures budget_counter_mirror_rule(start, shard, plan)
))]
pub fn budget_counter_mirror_plan(start: Option<u64>, shard: Option<u16>) -> BudgetCounterMirror {
    match (start, shard) {
        (None, None) => BudgetCounterMirror::Ignore,
        (None, Some(_)) => BudgetCounterMirror::RejectUnboundShard,
        (Some(start), None) => BudgetCounterMirror::Period(start),
        (Some(start), Some(shard)) => BudgetCounterMirror::Shard(start, shard),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetCounterSeed {
    pub period_start: u64,
    pub shard: u16,
    pub spent: u64,
    pub reserved: u64,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(rows =>
    ensures budget_counter_seed_rows_rule(start, spent, reserved, rows@)
))]
pub fn budget_counter_seed_rows(start: u64, spent: u64, reserved: u64) -> Vec<BudgetCounterSeed> {
    let mut rows: Vec<BudgetCounterSeed> = Vec::new();
    let mut shard: u16 = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant shard <= PLATFORM_COUNTER_COUNT, rows@.len() == shard,
            forall |i: int| 0 <= i < shard ==> budget_counter_seed_row(start, spent, reserved, i as u16, &(#[trigger] rows@[i])),
        decreases PLATFORM_COUNTER_COUNT - shard,
    ))]
    while shard < PLATFORM_COUNTER_COUNT {
        let (spent, reserved) = budget_counter_seed_balances(spent, reserved, shard);
        rows.push(BudgetCounterSeed {
            period_start: start,
            shard,
            spent,
            reserved,
            revision: 0,
        });
        shard += 1;
    }
    rows
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires counters matches Some(rows) ==> shard < rows@.len(),
    ensures budget_counter_selected_rule(counters, shard, result)
))]
pub fn budget_counter_selected<T>(counters: Option<&[T]>, shard: u16) -> Option<&T> {
    match counters {
        None => None,
        Some(rows) => Some(&rows[shard as usize]),
    }
}
