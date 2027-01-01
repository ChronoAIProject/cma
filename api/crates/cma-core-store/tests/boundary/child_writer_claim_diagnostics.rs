use cma_core_store::child_writer_claim_diagnostics::rules::{
    claim_elapsed_millis, remains_parent_write_conflict,
};

#[test]
fn claim_contention_and_duration_preserve_existing_bounds() {
    assert!(remains_parent_write_conflict(
        true,
        "parent_fence",
        Some(112)
    ));
    assert!(!remains_parent_write_conflict(
        true,
        "parent_read",
        Some(112)
    ));
    assert!(!remains_parent_write_conflict(true, "parent_fence", None));
    assert!(!remains_parent_write_conflict(
        false,
        "parent_fence",
        Some(112)
    ));
    assert_eq!(claim_elapsed_millis(0), 0);
    assert_eq!(claim_elapsed_millis(u64::MAX as u128), u64::MAX);
    assert_eq!(claim_elapsed_millis(u64::MAX as u128 + 3), 2);
}
