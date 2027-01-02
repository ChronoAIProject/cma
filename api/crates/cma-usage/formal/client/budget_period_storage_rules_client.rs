use cma_usage::budget_period_storage_rules::*;
use vstd::prelude::*;

verus! {
pub fn only_the_current_bson_layout_tag_is_accepted() {
    let plain = budget_period_layout(BudgetPeriodLayoutField::Missing);
    let counters = budget_period_layout(BudgetPeriodLayoutField::Int32(1));
    let newer = budget_period_layout(BudgetPeriodLayoutField::Int32(2));
    let wrong_type = budget_period_layout(BudgetPeriodLayoutField::Other);
    assert(plain == Some(false) && counters == Some(true) && newer.is_none() && wrong_type.is_none()); // checks budget_period_layout_rule as budget_period_layout with budget_period_storage_rules::only_the_current_bson_layout_tag_is_accepted in budget_period_storage_boundary::counter_layout_requires_the_exact_bson_discriminant
}

pub fn encoded_root_uses_the_layout_to_choose_its_balances() {
    let legacy = budget_period_encoded_root_balances(false, 11, 7);
    let partitioned = budget_period_encoded_root_balances(true, 11, 7);
    assert(legacy == (11u64, 7u64) && partitioned == (0u64, 0u64)); // checks budget_period_encoded_root_balances_rule as budget_period_encoded_root_balances with budget_period_storage_rules::encoded_root_uses_the_layout_to_choose_its_balances in budget_period_storage_boundary::only_counter_backed_roots_zero_both_balances
}

pub fn distributed_root_requires_zero_balances_and_the_actual_key() {
    proof { reveal_strlit("root"); reveal_strlit("wrong"); }
    let legacy = budget_period_root_identity("root", Some("root"), false, 9, 2);
    let contaminated = budget_period_root_identity("root", Some("root"), true, 0, 2);
    let foreign = budget_period_root_identity("root", Some("wrong"), true, 0, 0);
    let correct = budget_period_root_identity("root", Some("root"), true, 0, 0);
    assert(legacy && !contaminated && !foreign && correct); // checks budget_period_root_identity_rule as budget_period_root_identity with budget_period_storage_rules::distributed_root_requires_zero_balances_and_the_actual_key in budget_period_storage_boundary::root_decode_checks_actual_identity_and_both_balances
}

pub fn batch_root_selection_keeps_first_key_and_distinguishes_corruption() {
    proof { reveal_strlit("root"); reveal_strlit("counter"); }
    let ids = [Some("counter"), Some("root"), Some("root")];
    let malformed = [None, Some("counter")];
    let matching = budget_period_batch_root(&ids, "root");
    let corrupt = budget_period_batch_root(&malformed, "root");
    let empty = budget_period_batch_root(&[], "root");
    assert((matching matches BudgetPeriodBatchRoot::Found(index) && index == 1) && corrupt is Corrupt && empty is Missing); // checks budget_period_batch_root_rule as budget_period_batch_root with budget_period_storage_rules::batch_root_selection_keeps_first_key_and_distinguishes_corruption in budget_period_storage_boundary::the_batch_needs_the_first_exact_root
}

pub fn complete_counter_snapshots_keep_both_totals(rows: &[BudgetPeriodShardBalance])
    requires budget_period_has_all_shards(rows@), budget_period_prefix_totals_fit(rows@),
        budget_period_total(rows@, true) == 11, budget_period_total(rows@, false) == 7,
{
    let complete = budget_period_counter_totals(rows);
    let missing = budget_period_counter_totals(&[]);
    assert(complete == Some((11u64, 7u64)) && missing.is_none()); // checks budget_period_totals_rule as budget_period_counter_totals with budget_period_storage_rules::complete_counter_snapshots_keep_both_totals in budget_period_storage_boundary::signed_totals_require_one_row_per_original_shard
}

pub fn plain_roots_refuse_extra_batch_rows() {
    let plain = budget_period_batch_tail(false, 0);
    let unexpected = budget_period_batch_tail(false, 1);
    let distributed = budget_period_batch_tail(true, 16);
    let missing_shards = budget_period_batch_tail(true, 0);
    assert(plain == Some(false) && unexpected.is_none() && distributed == Some(true) && missing_shards == Some(true)); // checks budget_period_batch_tail_rule as budget_period_batch_tail with budget_period_storage_rules::plain_roots_refuse_extra_batch_rows in budget_period_storage_boundary::only_a_counter_root_can_have_a_counter_tail
}

}
