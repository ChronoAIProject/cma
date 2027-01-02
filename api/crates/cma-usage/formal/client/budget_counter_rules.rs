use cma_usage::budget_counter_rules::*;
use vstd::prelude::*;

verus! {
pub fn release_does_not_make_an_oversized_intermediate_balance_legal() {
    let max = i64::MAX as u64;
    let change = BudgetCounterChange { retained: 5, released: 15, debit: 12 };
    let intermediate = BudgetCounterChange { retained: max, released: max, debit: 0 };
    let accepted = budget_counter_balances(change, 0, 10);
    let rejected = budget_counter_balances(intermediate, 0, 1);
    let release_without_hold = budget_counter_balances(change, 0, 1);
    assert(accepted == Some((12, 0)) && rejected.is_none() && release_without_hold.is_none()); // checks budget_counter_balances_rule as budget_counter_balances with budget_counter_rules::release_does_not_make_an_oversized_intermediate_balance_legal in budget_counter_boundary::intermediate_reserve_and_spend_bounds
}

pub fn an_equal_release_never_increases_total() {
    let equal = budget_counter_increases_total(BudgetCounterChange { retained: 3, released: 15, debit: 12 });
    let added = budget_counter_increases_total(BudgetCounterChange { retained: 3, released: 14, debit: 12 });
    assert(!equal && added); // checks budget_counter_increases_rule as budget_counter_increases_total with budget_counter_rules::an_equal_release_never_increases_total in budget_counter_boundary::net_changes_use_a_strict_comparison
}

pub fn byte_partitions_wrap_without_entering_shard_zero() {
    let zero = budget_counter_partition(0);
    let last = budget_counter_partition(14);
    let wrapped = budget_counter_partition(15);
    assert(zero == 1 && last == 15 && wrapped == 1); // checks budget_counter_partition_rule as budget_counter_partition with budget_counter_rules::byte_partitions_wrap_without_entering_shard_zero in budget_counter_boundary::routing_uses_only_the_existing_new_shards
}

pub fn a_transition_fence_must_match_every_shard_exactly_once() {
    let below = budget_counter_fence_matches(15);
    let exact = budget_counter_fence_matches(16);
    let above = budget_counter_fence_matches(17);
    assert(!below && exact && !above); // checks budget_counter_fence_matches_rule as budget_counter_fence_matches with budget_counter_rules::a_transition_fence_must_match_every_shard_exactly_once in budget_counter_boundary::the_fence_needs_exactly_sixteen_matches
}

pub fn decimal_digits_keep_zero_and_order() {
    let mut decimal = Vec::new();
    decimal.push(b':');
    append_budget_counter_decimal(120, &mut decimal);
    append_budget_counter_decimal(0, &mut decimal);
    proof {
        reveal_with_fuel(budget_counter_decimal, 4);
    }
    assert(decimal@ =~= seq![b':', b'1', b'2', b'0', b'0']); // checks budget_counter_decimal_append_rule as budget_counter_decimal with budget_counter_rules::decimal_digits_keep_zero_and_order in budget_counter_boundary::counter_key_uses_the_existing_decimal_spelling
}

pub fn a_counter_key_contains_both_numeric_coordinates() {
    let key = budget_counter_key_bytes(12, 3);
    let ghost prefix = seq![b'p', b'l', b'a', b't', b'f', b'o', b'r', b'm', b'-', b'c', b'o', b'u', b'n', b't', b'e', b'r', b':'];
    let ghost expected = prefix + seq![b'1', b'2', b':', b'3'];
    proof {
        reveal_with_fuel(budget_counter_decimal, 3);
        assert(budget_counter_prefix() =~= prefix);
        assert(budget_counter_decimal(12) =~= seq![b'1', b'2']);
        assert(budget_counter_decimal(3) =~= seq![b'3']);
        assert(budget_counter_key_spec(12,3) =~= expected);
    }
    assert(key@ =~= expected); // checks budget_counter_key_rule as budget_counter_key_bytes with budget_counter_rules::a_counter_key_contains_both_numeric_coordinates in budget_counter_boundary::counter_key_uses_the_existing_decimal_spelling
}

pub fn the_counter_batch_has_all_sixteen_ordered_keys() {
    let keys = budget_counter_key_set(12);
    let ghost prefix = seq![b'p', b'l', b'a', b't', b'f', b'o', b'r', b'm', b'-', b'c', b'o', b'u', b'n', b't', b'e', b'r', b':'];
    let ghost first = prefix + seq![b'1', b'2', b':', b'0'];
    let ghost last = prefix + seq![b'1', b'2', b':', b'1', b'5'];
    proof {
        reveal_with_fuel(budget_counter_decimal, 4);
        assert(budget_counter_prefix() =~= prefix);
        assert(budget_counter_decimal(12) =~= seq![b'1', b'2']);
        assert(budget_counter_decimal(0) =~= seq![b'0']);
        assert(budget_counter_decimal(15) =~= seq![b'1', b'5']);
        assert(budget_counter_key_spec(12, 0) =~= first);
        assert(budget_counter_key_spec(12, 15) =~= last);
    }
    assert(keys@.len() == 16 && keys@[0]@ =~= first && keys@[15]@ =~= last); // checks budget_counter_key_set_rule as budget_counter_key_set with budget_counter_rules::the_counter_batch_has_all_sixteen_ordered_keys in budget_counter_boundary::counter_key_batch_includes_legacy_and_all_new_shards
}

pub fn stored_counter_key_and_all_signed_fields_must_agree() {
    let actual = [b'p', b'l', b'a', b't', b'f', b'o', b'r', b'm', b'-', b'c', b'o', b'u', b'n', b't', b'e', b'r', b':', b'1', b'2', b':', b'3'];
    let foreign = [b'p', b'l', b'a', b't', b'f', b'o', b'r', b'm', b'-', b'c', b'o', b'u', b'n', b't', b'e', b'r', b':', b'1', b'2', b':', b'4'];
    let good = budget_counter_row_admitted(12, 12, 3, Some(&actual), [9, 2, 5]);
    let wrong_key = budget_counter_row_admitted(12, 12, 3, Some(&foreign), [9, 2, 5]);
    let bad_reserve = budget_counter_row_admitted(12, 12, 3, Some(&actual), [9, i64::MAX as u64 + 1, 5]);
    let missing_key = budget_counter_row_admitted(12, 12, 3, None, [9, 2, 5]);
    proof {
        reveal_with_fuel(budget_counter_decimal, 3);
        assert(budget_counter_prefix() =~= actual@.take(17));
        assert(budget_counter_decimal(12) =~= seq![b'1', b'2']);
        assert(budget_counter_decimal(3) =~= seq![b'3']);
        assert(budget_counter_key_spec(12, 3) =~= actual@);
        assert(foreign@[20] != actual@[20]);
    }
    assert(good && !wrong_key && !bad_reserve && !missing_key); // checks budget_counter_row_rule as budget_counter_row_admitted with budget_counter_rules::stored_counter_key_and_all_signed_fields_must_agree in budget_counter_boundary::counter_decode_checks_the_original_key_coordinates_and_signed_fields
}

pub fn counter_write_keeps_the_exact_compare_revision() {
    let last = budget_counter_revision(i64::MAX as u64 - 1);
    let overflow = budget_counter_revision(i64::MAX as u64);
    assert((last matches Some((expected, next)) && expected as int == i64::MAX as int - 1 && next == i64::MAX as u64) && overflow.is_none()); // checks budget_counter_revision_rule as budget_counter_revision with budget_counter_rules::counter_write_keeps_the_exact_compare_revision in budget_counter_boundary::counter_write_fences_the_original_revision
}

}
