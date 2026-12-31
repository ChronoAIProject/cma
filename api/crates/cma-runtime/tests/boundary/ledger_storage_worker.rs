use cma_runtime::ledger_storage_worker::{
    reclaim_poll, reserve_target, worker_open, worker_reclaim_due, worker_releases_reserve,
    worker_send, worker_validation, ReclaimAction, ReclaimPoll, ReserveTarget, WorkerOpen,
    WorkerSend, WorkerSendAction, WorkerValidation,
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

#[test]
fn queued_work_precedes_idle_reclaim() {
    assert!(matches!(
        reclaim_poll(ReclaimPoll::Message("work"), "store", 300),
        ReclaimAction::Dispatch("work")
    ));
    assert!(matches!(
        reclaim_poll(ReclaimPoll::<&str>::Idle, "store", 300),
        ReclaimAction::Reclaim("store", 300)
    ));
    assert!(matches!(
        reclaim_poll(ReclaimPoll::<&str>::Closed, "store", 300),
        ReclaimAction::Stop
    ));
}

#[test]
fn queue_full_and_worker_closed_are_distinct() {
    use WorkerSendAction::{Accepted, Busy, Hold};
    assert!(matches!(worker_send(WorkerSend::Sent), Accepted));
    assert!(matches!(worker_send(WorkerSend::Full), Busy));
    assert!(matches!(worker_send(WorkerSend::Closed), Hold));
}

#[test]
fn validation_refusal_keeps_the_worker_and_original_error() {
    assert!(matches!(
        worker_validation("worker", Ok::<(), &str>(())),
        WorkerValidation::Keep("worker")
    ));
    assert!(matches!(
        worker_validation("worker", Err("refusal")),
        WorkerValidation::CloseAndRefuse("worker", "refusal")
    ));
}

#[test]
fn worker_opens_the_original_held_source() {
    use WorkerOpen::{Anchored, Native};
    assert!(matches!(
        worker_open("native", true, Some("vfs"), None::<&str>),
        Native("native", true, Some("vfs"))
    ));
    assert!(matches!(
        worker_open("native", false, None::<&str>, Some("held")),
        Anchored("held")
    ));
}
