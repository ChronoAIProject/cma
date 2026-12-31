use cma_runtime::ledger_store_paths::{
    storage_reserve, storage_reserve_is_full, storage_reserve_writes, store_preparation,
    RESERVE_BLOCK_BYTES,
};

#[test]
fn creation_skips_only_the_new_directory() {
    assert_eq!(store_preparation(true), ("create_store", 1, true));
    assert_eq!(store_preparation(false), ("open_existing_store", 0, false));
}

#[test]
fn full_reserve_requires_exact_length_and_allocated_blocks() {
    assert_eq!(storage_reserve(0, 0), Some(0));
    assert_eq!(storage_reserve(16_777_216, 32_768), Some(16_777_216));
    assert_eq!(storage_reserve(16_777_216, 32_767), None);
    assert_eq!(storage_reserve(16_777_216, u64::MAX), None);
    assert_eq!(storage_reserve(16_777_215, 32_768), None);
    assert_eq!(storage_reserve(16_777_217, 32_769), None);
}

#[test]
fn only_a_full_reserve_admits_fresh_work() {
    assert!(!storage_reserve_is_full(0));
    assert!(!storage_reserve_is_full(16_777_215));
    assert!(storage_reserve_is_full(16_777_216));
    assert!(!storage_reserve_is_full(16_777_217));
}

#[test]
fn full_reserve_writes_exact_original_blocks() {
    let (fill, count) = storage_reserve_writes();
    assert_eq!(RESERVE_BLOCK_BYTES, 65_536);
    assert_eq!(fill, 0xa5);
    assert_eq!(count, 256);
}
