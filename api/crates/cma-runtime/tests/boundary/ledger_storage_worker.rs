use cma_runtime::ledger_storage_worker::{
    reserve_target, worker_reclaim_due, worker_releases_reserve, ReserveTarget,
};

#[test]
fn reclaim_requires_original_store_and_exact_elapsed_changes() {
    assert_eq!(worker_reclaim_due(Some("store"), 300, 44), Some("store"));
    assert_eq!(worker_reclaim_due(Some("store"), 300, 45), None);
    assert_eq!(worker_reclaim_due(Some("store"), u64::MAX, u64::MAX), None);
    assert_eq!(worker_reclaim_due(Some("store"), 0, 1), None);
    assert_eq!(worker_reclaim_due(None::<&str>, 512, 0), None);
}

#[test]
fn only_the_storage_hold_releases_reserve() {
    assert!(worker_releases_reserve(Some(
        b"mutation_ledger_storage_hold"
    )));
    assert!(!worker_releases_reserve(Some(
        b"mutation_ledger_storage_invalid"
    )));
    assert!(!worker_releases_reserve(Some(
        b"mutation_ledger_storage_hold "
    )));
    assert!(!worker_releases_reserve(None));
}

#[test]
fn held_directory_keeps_the_reserve_release_target() {
    assert!(matches!(
        reserve_target("path", Some("held")),
        ReserveTarget::Anchored("held")
    ));
    assert!(matches!(
        reserve_target("path", None::<&str>),
        ReserveTarget::Native("path")
    ));
}
