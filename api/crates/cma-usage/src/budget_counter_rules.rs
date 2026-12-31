//! Routing, identity and accounting for distributed budget counters.

use crate::budget::PLATFORM_COUNTER_COUNT;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_counter_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct BudgetCounterChange {
    pub retained: u64,
    pub released: u64,
    pub debit: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_counter_balances_rule(change, spent, reserved, result)
))]
pub fn budget_counter_balances(
    change: BudgetCounterChange,
    spent: u64,
    reserved: u64,
) -> Option<(u64, u64)> {
    let held = reserved as u128 + change.retained as u128;
    if held > i64::MAX as u128 || held < change.released as u128 {
        return None;
    }
    let next_spent = spent as u128 + change.debit as u128;
    if next_spent > i64::MAX as u128 {
        return None;
    }
    Some((next_spent as u64, (held - change.released as u128) as u64))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_counter_increases_rule(change, result)
))]
pub fn budget_counter_increases_total(change: BudgetCounterChange) -> bool {
    change.retained as u128 + change.debit as u128 > change.released as u128
}

#[cfg_attr(verus_keep_ghost, verus_spec(shard =>
    ensures budget_counter_partition_rule(digest_prefix, shard)
))]
pub fn budget_counter_partition(digest_prefix: u8) -> u16 {
    1 + u16::from(digest_prefix) % (PLATFORM_COUNTER_COUNT - 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fenced =>
    ensures budget_counter_fence_matches_rule(matched, fenced)
))]
pub fn budget_counter_fence_matches(matched: u64) -> bool {
    matched == u64::from(PLATFORM_COUNTER_COUNT)
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures budget_counter_decimal_append_rule(value, old(bytes)@, final(bytes)@),
    decreases value,
))]
pub fn append_budget_counter_decimal(value: u64, bytes: &mut Vec<u8>) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost before = bytes@; }
    if value >= 10 {
        append_budget_counter_decimal(value / 10, bytes);
    }
    bytes.push(b'0' + (value % 10) as u8);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let digit = (b'0' + value % 10) as u8;
        if value >= 10 {
            let leading = budget_counter_decimal((value / 10) as u64);
            assert((before + leading).push(digit) =~= before + leading.push(digit));
        } else {
            assert(before.push(digit) =~= before + seq![digit]);
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_counter_key_rule(start, shard, result@)
))]
pub fn budget_counter_key_bytes(start: u64, shard: u16) -> Vec<u8> {
    let prefix = [
        b'p', b'l', b'a', b't', b'f', b'o', b'r', b'm', b'-', b'c', b'o', b'u', b'n', b't', b'e',
        b'r', b':',
    ];
    let mut bytes = Vec::with_capacity(43);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), bytes@ == prefix@.take(index as int),
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        bytes.push(prefix[index]);
        index += 1;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(bytes@ =~= prefix@.take(index as int)); }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(bytes@ =~= prefix@); assert(prefix@ =~= budget_counter_prefix()); }
    append_budget_counter_decimal(start, &mut bytes);
    bytes.push(b':');
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(bytes@ =~= prefix@ + budget_counter_decimal(start) + seq![b':']); }
    append_budget_counter_decimal(shard as u64, &mut bytes);
    bytes
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_counter_key_set_rule(start, result@)
))]
pub fn budget_counter_key_set(start: u64) -> Vec<Vec<u8>> {
    let mut keys: Vec<Vec<u8>> = Vec::new();
    let mut shard = 0u16;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            shard <= PLATFORM_COUNTER_COUNT,
            keys@.len() == shard,
            forall |i: int| 0 <= i < shard ==> (#[trigger] keys@[i])@ == budget_counter_key_spec(start, i as u16),
        decreases PLATFORM_COUNTER_COUNT - shard,
    ))]
    while shard < PLATFORM_COUNTER_COUNT {
        keys.push(budget_counter_key_bytes(start, shard));
        shard += 1;
    }
    keys
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_counter_row_rule(start, decoded_start, shard, stored_id, values, result)
))]
pub fn budget_counter_row_admitted(
    start: u64,
    decoded_start: u64,
    shard: u16,
    stored_id: Option<&[u8]>,
    values: [u64; 3],
) -> bool {
    if decoded_start != start || shard >= PLATFORM_COUNTER_COUNT {
        return false;
    }
    let Some(id) = stored_id else {
        return false;
    };
    let key = budget_counter_key_bytes(start, shard);
    if id.len() != key.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= key.len(), key.len() == id.len(),
            key@ == budget_counter_key_spec(start, shard),
            start == decoded_start, shard < PLATFORM_COUNTER_COUNT, stored_id == Some(id),
            forall |i: int| 0 <= i < index ==> (#[trigger] id@[i]) == key@[i],
        decreases key.len() - index,
    ))]
    while index < key.len() {
        if id[index] != key[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(id@[index as int] != key@[index as int]);
                assert(id@ != key@);
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(id@ =~= key@); }
    values[0] <= i64::MAX as u64 && values[1] <= i64::MAX as u64 && values[2] <= i64::MAX as u64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_counter_revision_rule(previous, result)
))]
pub fn budget_counter_revision(previous: u64) -> Option<(i64, u64)> {
    if previous >= i64::MAX as u64 {
        return None;
    }
    Some((previous as i64, previous + 1))
}
