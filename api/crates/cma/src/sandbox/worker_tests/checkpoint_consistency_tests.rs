use super::background_checkpoint_tests::{begin_export_source_pause, export_dependencies, fixture};
use super::*;
use crate::sandbox::offline_snapshot_export::OfflineSnapshotExport;
use layer3_adapter::HomeSnapshotStore as _;

#[tokio::test]
async fn lifecycle_worker_future_stays_within_the_stack_budget() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let future = harness.worker.run_one(&created.id, start_time(&created));
    let bytes = std::mem::size_of_val(&future);
    assert!(bytes <= 64 * 1024, "worker future occupies {bytes} bytes");
}

#[tokio::test]
async fn replacing_export_source_cancels_the_capture_without_publishing_an_archive() {
    let (harness, original, now, homes) = fixture().await;
    let runtime_requests = harness.backend.requests().await.len();
    let export = OfflineSnapshotExport::new(
        harness.store.clone(),
        "export-worker".into(),
        Arc::new(harness.policy.clone()),
        export_dependencies(&homes),
    );
    assert_eq!(export.run_once(now).await, Ok(1));
    assert_eq!(export.run_once(now + Duration::from_secs(1)).await, Ok(1));
    let captured = homes.snapshot_inventory().await.unwrap();
    assert_eq!(captured.len(), 1);

    let parent = harness.stored(&original.id).await;
    let mut replacing = parent.clone();
    begin_export_source_pause(&mut replacing, now + Duration::from_secs(2));
    harness
        .store
        .save_sandbox(parent.revision, replacing)
        .await
        .unwrap();
    assert_eq!(export.run_once(now + Duration::from_secs(3)).await, Ok(1));
    let cancelled = harness.stored(&original.id).await;
    assert!(
        cancelled
            .lifecycle
            .background_checkpoint
            .as_ref()
            .unwrap()
            .progress
            .cancelled
    );
    assert!(cancelled.lifecycle.checkpoints.latest.is_none());
    assert_eq!(homes.snapshot_inventory().await.unwrap(), captured);

    assert_eq!(export.run_once(now + Duration::from_secs(4)).await, Ok(1));
    assert!(homes.snapshot_inventory().await.unwrap().is_empty());
    let current = harness.stored(&original.id).await;
    assert_eq!(current.lifecycle.home, original.lifecycle.home);
    assert_eq!(current.lifecycle.checkpoint_epoch_high_water, 1);
    assert!(current.lifecycle.background_checkpoint.is_none());
    assert!(current.lifecycle.checkpoints.latest.is_none());
    assert_eq!(harness.backend.requests().await.len(), runtime_requests);
}
