verus! {

pub open spec fn budget_counter_balances_rule(
    change: BudgetCounterChange, spent: u64, reserved: u64, result: Option<(u64, u64)>,
) -> bool {
    let held = reserved as int + change.retained as int;
    let total = spent as int + change.debit as int;
    let admissible = change.released <= held <= i64::MAX && total <= i64::MAX;
    match result {
        Some((next_spent, next_reserved)) =>
            admissible && next_spent as int == total && next_reserved as int + change.released == held,
        None => !admissible,
    }
}

pub open spec fn budget_counter_increases_rule(change: BudgetCounterChange, result: bool) -> bool {
    result == (change.retained as int + change.debit as int > change.released as int)
}

pub open spec fn budget_counter_partition_rule(digest_prefix: u8, shard: u16) -> bool {
    &&& 1 <= shard < PLATFORM_COUNTER_COUNT
    &&& shard as int - 1 == digest_prefix as int % (PLATFORM_COUNTER_COUNT as int - 1)
}

pub open spec fn budget_counter_fence_matches_rule(matched: u64, fenced: bool) -> bool {
    fenced == (matched == PLATFORM_COUNTER_COUNT)
}

pub open spec fn budget_counter_decimal(value: u64) -> Seq<u8>
    decreases value
{
    let last = (b'0' + value % 10) as u8;
    if value < 10 {
        seq![last]
    } else {
        budget_counter_decimal((value / 10) as u64).push(last)
    }
}

pub open spec fn budget_counter_decimal_append_rule(value: u64, before: Seq<u8>, after: Seq<u8>) -> bool {
    after == before + budget_counter_decimal(value)
}

pub open spec fn budget_counter_key_rule(start: u64, shard: u16, result: Seq<u8>) -> bool {
    result == budget_counter_key_spec(start, shard)
}

pub open spec fn budget_counter_prefix() -> Seq<u8> {
    seq![b'p', b'l', b'a', b't', b'f', b'o', b'r', b'm', b'-', b'c', b'o', b'u', b'n', b't', b'e', b'r', b':']
}

pub open spec fn budget_counter_key_spec(start: u64, shard: u16) -> Seq<u8> {
    budget_counter_prefix() + budget_counter_decimal(start) + seq![b':'] + budget_counter_decimal(shard as u64)
}

pub open spec fn budget_counter_key_set_rule(start: u64, keys: Seq<Vec<u8>>) -> bool {
    &&& keys.len() == PLATFORM_COUNTER_COUNT
    &&& forall |i: int| 0 <= i < keys.len() ==> (#[trigger] keys[i])@ == budget_counter_key_spec(start, i as u16)
}

pub open spec fn budget_counter_row_rule(
    start: u64, decoded_start: u64, shard: u16, stored_id: Option<&[u8]>, values: [u64; 3], result: bool,
) -> bool {
    result == (decoded_start == start && shard < PLATFORM_COUNTER_COUNT
        && (stored_id matches Some(id) && id@ == budget_counter_key_spec(start, shard))
        && values@[0] <= i64::MAX && values@[1] <= i64::MAX && values@[2] <= i64::MAX)
}

pub open spec fn budget_counter_revision_rule(previous: u64, result: Option<(i64, u64)>) -> bool {
    match result {
        Some((expected, next)) =>
            expected as int == previous as int && next as int == previous as int + 1 && next <= i64::MAX,
        None => previous >= i64::MAX,
    }
}

}
