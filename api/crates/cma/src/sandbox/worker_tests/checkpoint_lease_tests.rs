use super::background_checkpoint_tests::{export_dependencies, fixture, SnapshotBarrier};
use super::*;
use crate::sandbox::offline_snapshot_export::OfflineSnapshotExport;
use layer3_adapter::HomeSnapshotStore as _;

#[tokio::test(start_paused = true)]
async fn replacement_export_claim_reuses_the_snapshot_and_refuses_the_late_result() {
    let (harness, original, now, homes) = fixture().await;
    let worker = |holder: &str| {
        OfflineSnapshotExport::new(
            harness.store.clone(),
            holder.into(),
            Arc::new(harness.policy.clone()),
            export_dependencies(&homes),
        )
    };
    let incumbent = worker("export-a");
    let successor = worker("export-b");
    assert_eq!(incumbent.run_once(now).await, Ok(1));

    let barrier = Arc::new(SnapshotBarrier::default());
    *homes.snapshot_barrier.lock().unwrap() = Some(barrier.clone());
    let stale = tokio::spawn(async move { incumbent.run_once(now + Duration::from_secs(1)).await });
    barrier.captured.notified().await;
    let abandoned = harness.stored(&original.id).await;
    let capture = abandoned.lifecycle.background_checkpoint.as_ref().unwrap();
    assert_eq!(capture.plan.snapshot.epoch, 1);
    let lease = capture.work.lease.as_ref().unwrap();
    assert_eq!(lease.holder, "export-a");
    assert_eq!(lease.fence, 1);
    assert!(capture.progress.snapshot.is_none());
    assert_eq!(homes.snapshot_inventory().await.unwrap().len(), 1);

    assert_eq!(
        successor.run_once(now + Duration::from_secs(2)).await,
        Ok(0)
    );
    assert_eq!(harness.stored(&original.id).await, abandoned);
    // Advance the successor's persisted wall clock without allowing the
    // incumbent's effect timeout to release the old reply first.
    assert_eq!(
        successor.run_once(now + Duration::from_secs(302)).await,
        Ok(1)
    );
    let recovered = harness.stored(&original.id).await;
    let capture = recovered.lifecycle.background_checkpoint.as_ref().unwrap();
    assert!(capture.work.lease.is_none());
    let inventory = homes.snapshot_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(
        capture.progress.snapshot.as_ref().unwrap().receipt,
        inventory[0].receipt
    );
    assert_eq!(capture.plan.snapshot, inventory[0].request);

    barrier.release.notify_one();
    assert_eq!(stale.await.unwrap(), Ok(0));
    assert_eq!(harness.stored(&original.id).await, recovered);
}
