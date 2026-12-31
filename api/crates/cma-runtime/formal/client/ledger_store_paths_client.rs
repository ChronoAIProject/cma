use cma_runtime::ledger_store_paths::{
    storage_reserve, storage_reserve_is_full, storage_reserve_writes, store_preparation,
};
use vstd::prelude::*;

verus! {

pub fn check_store_preparation() {
    let fresh = store_preparation(true);
    let existing = store_preparation(false);
    proof! {
        reveal_strlit("create_store");
        reveal_strlit("open_existing_store");
    }
    assert(fresh.0@ =~= "create_store"@ && fresh.1 == 1 && fresh.2 && existing.0@ =~= "open_existing_store"@ && existing.1 == 0 && !existing.2); // checks store_preparation_rule with ledger_store_paths_client::check_store_preparation in ledger_store_paths::creation_skips_only_the_new_directory
}

pub fn check_storage_reserve() {
    let spent = storage_reserve(0, 0);
    let full = storage_reserve(16_777_216, 32_768);
    let sparse = storage_reserve(16_777_216, 32_767);
    let overflow = storage_reserve(16_777_216, u64::MAX);
    assert(spent == Some(0u64) && full == Some(16_777_216u64) && sparse.is_none() && overflow.is_none()); // checks storage_reserve_rule with ledger_store_paths_client::check_storage_reserve in ledger_store_paths::full_reserve_requires_exact_length_and_allocated_blocks
}

pub fn check_storage_reserve_full() {
    let full = storage_reserve_is_full(16_777_216);
    let spent = storage_reserve_is_full(0);
    assert(full && !spent); // checks storage_reserve_full_rule with ledger_store_paths_client::check_storage_reserve_full in ledger_store_paths::only_a_full_reserve_admits_fresh_work
}

pub fn check_storage_reserve_writes() {
    let (block, count) = storage_reserve_writes();
    assert(block@[0] == 0xa5 && block@[65535] == 0xa5 && count == 256); // checks storage_reserve_write_rule with ledger_store_paths_client::check_storage_reserve_writes in ledger_store_paths::full_reserve_writes_exact_original_blocks
}

}
