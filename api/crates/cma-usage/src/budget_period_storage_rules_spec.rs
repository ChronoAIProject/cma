verus! {

pub open spec fn budget_period_layout_rule(field: BudgetPeriodLayoutField, distributed: Option<bool>) -> bool {
    match field {
        BudgetPeriodLayoutField::Missing => distributed == Some(false),
        BudgetPeriodLayoutField::Int32(value) if value == BUDGET_PERIOD_COUNTER_LAYOUT =>
            distributed == Some(true),
        _ => distributed.is_none(),
    }
}

pub open spec fn budget_period_encoded_root_balances_rule(
    distributed: bool, spent: u64, reserved: u64, result: (u64, u64),
) -> bool {
    (distributed ==> result == (0u64, 0u64)) && (!distributed ==> result == (spent, reserved))
}

pub open spec fn budget_period_root_id_matches(actual: Option<&str>, expected: &str) -> bool {
    actual matches Some(id) && id@ == expected@
}

pub open spec fn budget_period_root_identity_rule(
    expected: &str, actual: Option<&str>, distributed: bool, spent: u64, reserved: u64, admitted: bool,
) -> bool {
    admitted == (budget_period_root_id_matches(actual, expected)
        && (distributed ==> spent == 0 && reserved == 0))
}

pub open spec fn budget_period_batch_root_rule(
    ids: Seq<Option<&str>>, root: &str, found: BudgetPeriodBatchRoot,
) -> bool {
    match found {
        BudgetPeriodBatchRoot::Missing => ids.len() == 0,
        BudgetPeriodBatchRoot::Corrupt => ids.len() > 0
            && forall |i: int| 0 <= i < ids.len() ==> !budget_period_root_id_matches(#[trigger] ids[i], root),
        BudgetPeriodBatchRoot::Found(index) => index < ids.len()
            && budget_period_root_id_matches(ids[index as int], root)
            && forall |i: int| 0 <= i < index ==> !budget_period_root_id_matches(#[trigger] ids[i], root),
    }
}

pub open spec fn budget_period_total(rows: Seq<BudgetPeriodShardBalance>, spent: bool) -> int
    decreases rows.len()
{
    if rows.len() == 0 {
        0
    } else {
        let tail = rows.last();
        budget_period_total(rows.drop_last(), spent)
            + if spent { tail.spent as int } else { tail.reserved as int }
    }
}

pub open spec fn budget_period_has_all_shards(rows: Seq<BudgetPeriodShardBalance>) -> bool {
    rows.len() == PLATFORM_COUNTER_COUNT
        && forall |i: int| 0 <= i < rows.len() ==> (#[trigger] rows[i]).shard == i
}

pub open spec fn budget_period_prefix_fits(rows: Seq<BudgetPeriodShardBalance>, end: int) -> bool {
    budget_period_total(rows.take(end), true) <= i64::MAX
        && budget_period_total(rows.take(end), false) <= i64::MAX
}

pub open spec fn budget_period_prefix_totals_fit(rows: Seq<BudgetPeriodShardBalance>) -> bool {
    forall |end: int| 0 <= end <= rows.len() ==> #[trigger] budget_period_prefix_fits(rows, end)
}

pub open spec fn budget_period_totals_rule(
    rows: Seq<BudgetPeriodShardBalance>, result: Option<(u64, u64)>,
) -> bool {
    let valid = budget_period_has_all_shards(rows) && budget_period_prefix_totals_fit(rows);
    match result {
        Some((spent, reserved)) => valid && spent as int == budget_period_total(rows, true)
            && reserved as int == budget_period_total(rows, false),
        None => !valid,
    }
}

pub open spec fn budget_period_batch_tail_rule(
    distributed: bool, remaining: usize, result: Option<bool>,
) -> bool {
    &&& (result == Some(true)) == distributed
    &&& (result == Some(false)) == (!distributed && remaining == 0)
    &&& result.is_none() == (!distributed && remaining != 0)
}

}
