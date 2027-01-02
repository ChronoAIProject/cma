verus! {

pub open spec fn budget_counter_conversion_rule<T>(
    enabled: bool, counters: Option<T>, convert: bool,
) -> bool {
    convert == (enabled && counters.is_none())
}

pub open spec fn budget_counter_seed_rule(
    spent: u64, reserved: u64, shard: u16, seed: (u64, u64),
) -> bool {
    (shard == 0 ==> seed == (spent, reserved))
        && (shard != 0 ==> seed == (0u64, 0u64))
}

pub open spec fn budget_counter_root_write_rule(
    shard: Option<u16>, metadata_changed: bool, write: bool,
) -> bool {
    write == (shard.is_none() || metadata_changed)
}

pub open spec fn budget_counter_mirror_rule(
    start: Option<u64>, shard: Option<u16>, plan: BudgetCounterMirror,
) -> bool {
    match plan {
        BudgetCounterMirror::Ignore => start.is_none() && shard.is_none(),
        BudgetCounterMirror::RejectUnboundShard => start.is_none() && shard.is_some(),
        BudgetCounterMirror::Period(period) => start == Some(period) && shard.is_none(),
        BudgetCounterMirror::Shard(period, partition) => start == Some(period) && shard == Some(partition),
    }
}

pub open spec fn budget_counter_seed_row(
    start: u64, spent: u64, reserved: u64, shard: u16, row: &BudgetCounterSeed,
) -> bool {
    &&& row.period_start == start
    &&& row.shard == shard
    &&& row.revision == 0
    &&& budget_counter_seed_rule(spent, reserved, shard, (row.spent, row.reserved))
}

pub open spec fn budget_counter_seed_rows_rule(
    start: u64, spent: u64, reserved: u64, rows: Seq<BudgetCounterSeed>,
) -> bool {
    &&& rows.len() == PLATFORM_COUNTER_COUNT
    &&& forall |i: int| 0 <= i < rows.len() ==> budget_counter_seed_row(start, spent, reserved, i as u16, &(#[trigger] rows[i]))
}

pub open spec fn budget_counter_selected_rule<T>(
    counters: Option<&[T]>, shard: u16, selected: Option<&T>,
) -> bool {
    match counters {
        None => selected.is_none(),
        Some(rows) => selected matches Some(entry) && entry == &rows@[shard as int],
    }
}

}
