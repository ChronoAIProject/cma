use cma_usage::budget_counter_accounting_rules::*;
use vstd::prelude::*;

verus! {
pub fn only_enabled_legacy_snapshots_convert() {
    let legacy = budget_counter_should_convert::<u8>(true, None);
    let disabled = budget_counter_should_convert::<u8>(false, None);
    let converted = budget_counter_should_convert(true, Some(7u8));
    assert(legacy && !disabled && !converted); // checks budget_counter_conversion_rule as budget_counter_should_convert with budget_counter_accounting_rules::only_enabled_legacy_snapshots_convert in budget_counter_accounting_boundary::conversion_requires_enabled_and_no_existing_counters
}

pub fn legacy_amounts_go_to_shard_zero() {
    let legacy = budget_counter_seed_balances(11, 7, 0);
    let new = budget_counter_seed_balances(11, 7, 1);
    assert(legacy == (11u64, 7u64) && new == (0u64, 0u64)); // checks budget_counter_seed_rule as budget_counter_seed_balances with budget_counter_accounting_rules::legacy_amounts_go_to_shard_zero in budget_counter_accounting_boundary::legacy_amounts_remain_in_shard_zero
}

pub fn only_root_accounting_or_changed_metadata_writes_root() {
    let root_accounting = budget_counter_reservation_writes_root(None, false);
    let routine = budget_counter_reservation_writes_root(Some(15), false);
    let changed = budget_counter_reservation_writes_root(Some(15), true);
    assert(root_accounting && !routine && changed); // checks budget_counter_root_write_rule as budget_counter_reservation_writes_root with budget_counter_accounting_rules::only_root_accounting_or_changed_metadata_writes_root in budget_counter_accounting_boundary::routine_partition_reservations_do_not_write_root
}

pub fn charge_target_retains_both_coordinates() {
    let ignored = budget_counter_mirror_plan(None, None);
    let rejected = budget_counter_mirror_plan(None, Some(6));
    let legacy = budget_counter_mirror_plan(Some(120), None);
    let recorded = budget_counter_mirror_plan(Some(240), Some(6));
    let ghost legacy_matches = legacy matches BudgetCounterMirror::Period(period) && period == 120;
    let ghost recorded_matches = recorded matches BudgetCounterMirror::Shard(period, shard) && period == 240 && shard == 6;
    assert(ignored is Ignore && rejected is RejectUnboundShard && legacy_matches && recorded_matches); // checks budget_counter_mirror_rule as budget_counter_mirror_plan with budget_counter_accounting_rules::charge_target_retains_both_coordinates in budget_counter_accounting_boundary::mirror_routes_the_actual_period_and_shard
}

pub fn converted_counter_rows_keep_period_legacy_amounts_and_revision() {
    let rows = budget_counter_seed_rows(120, 11, 7);
    let ghost first = rows@[0];
    let ghost last = rows@[15];
    assert(rows@.len() == 16 && (first.period_start, first.shard, first.spent, first.reserved, first.revision) == (120u64, 0u16, 11u64, 7u64, 0u64) && (last.period_start, last.shard, last.spent, last.reserved, last.revision) == (120u64, 15u16, 0u64, 0u64, 0u64)); // checks budget_counter_seed_rows_rule as budget_counter_seed_rows with budget_counter_accounting_rules::converted_counter_rows_keep_period_legacy_amounts_and_revision in budget_counter_accounting_boundary::conversion_seeds_all_sixteen_original_partition_rows
}

pub fn the_recorded_shard_selects_its_exact_snapshot_row() {
    let rows = [7u64, 9u64];
    let selected = budget_counter_selected(Some(&rows), 1);
    let none = budget_counter_selected::<u64>(None, 0);
    assert((selected matches Some(entry) && *entry == 9) && none.is_none()); // checks budget_counter_selected_rule as budget_counter_selected with budget_counter_accounting_rules::the_recorded_shard_selects_its_exact_snapshot_row in budget_counter_accounting_boundary::settlement_uses_the_original_partition
}

}
