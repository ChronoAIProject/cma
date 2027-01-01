use cma_core_store::snapshot_sandbox_read::rules::snapshot_uses_batch;

#[test]
fn batch_requires_the_existing_snapshot_and_batch_switches() {
    assert!(!snapshot_uses_batch(false, false));
    assert!(!snapshot_uses_batch(false, true));
    assert!(!snapshot_uses_batch(true, false));
    assert!(snapshot_uses_batch(true, true));
}
