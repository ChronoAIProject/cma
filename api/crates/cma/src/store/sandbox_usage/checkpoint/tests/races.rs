use super::*;
use layer2_core::sandbox::TypedFailure;
use layer2_core::sandbox_usage::timestamp;
use std::{cell::RefCell, sync::Arc, time::Duration};
use tokio::sync::oneshot;

mod accounting;
mod renewal;

use accounting::{accounting, assert_interval};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::store::sandbox_usage::checkpoint) enum Point {
    LeaseRead,
    EvidenceWritten,
}

struct Gate {
    point: Point,
    entered: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
}

tokio::task_local! {
    static TEST_GATE: RefCell<Option<Gate>>;
}

pub(in crate::store::sandbox_usage::checkpoint) async fn pause(point: Point) {
    let gate = TEST_GATE
        .try_with(|gate| {
            let mut gate = gate.borrow_mut();
            if gate.as_ref()?.point == point {
                gate.take()
            } else {
                None
            }
        })
        .ok()
        .flatten();
    if let Some(gate) = gate {
        gate.entered.send(()).unwrap();
        let _ = gate.release.await;
    }
}

async fn start(
    store: &MongoSandboxStore,
    source: UsageCheckpointAuthority,
    lease: impl Into<Arc<CheckpointLease>>,
    point: Point,
) -> (
    tokio::task::JoinHandle<Result<UsageCheckpointOutcome, SandboxStoreError>>,
    oneshot::Sender<()>,
) {
    let (entered, ready) = oneshot::channel();
    let (release, until_released) = oneshot::channel();
    let store = store.clone();
    let lease = lease.into();
    let worker = tokio::spawn(async move {
        TEST_GATE
            .scope(
                RefCell::new(Some(Gate {
                    point,
                    entered,
                    release: until_released,
                })),
                store.checkpoint_claimed(&source, &lease, 120),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), ready)
        .await
        .unwrap()
        .unwrap();
    (worker, release)
}

async fn expire(store: &MongoSandboxStore, id: &str) {
    let result = checkpoint_lease::collection(store)
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"lease_until":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

async fn lease_row(store: &MongoSandboxStore, id: &str) -> Document {
    checkpoint_lease::collection(store)
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap()
}

fn observed_second(lease: &CheckpointLease) -> u64 {
    u64::try_from(lease.observed_at.timestamp_millis()).unwrap() / 1_000
}

fn assert_due(row: &Document, observed: DateTime) {
    assert_eq!(row.get_datetime("last_checkpoint_at").unwrap(), &observed);
    assert_eq!(
        row.get_datetime("next_due_at").unwrap().timestamp_millis(),
        observed.timestamp_millis() + 120_000,
    );
}

async fn await_checkpoint(
    worker: tokio::task::JoinHandle<Result<UsageCheckpointOutcome, SandboxStoreError>>,
) -> Result<UsageCheckpointOutcome, SandboxStoreError> {
    tokio::time::timeout(Duration::from_secs(15), worker)
        .await
        .expect("checkpoint settled")
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn shared_generation_writers_commit_one_interval_and_due_time() {
    let (db, store, id) = checkpoint_fixture(true, None).await;
    let source = authority(&store, &id).await;
    let lease = Arc::new(
        CheckpointLease::claim(&store, &id, "shared-fixture", 120)
            .await
            .unwrap()
            .unwrap(),
    );
    let before = accounting(&db, &store, &id).await;

    // Both Mongo transactions must accept the same lease before either can write.
    let (first, release_first) =
        start(&store, source.clone(), lease.clone(), Point::LeaseRead).await;
    let (second, release_second) = start(&store, source, lease.clone(), Point::LeaseRead).await;
    release_first.send(()).unwrap();
    let first = await_checkpoint(first).await;
    let winner = accounting(&db, &store, &id).await;
    let due = lease_row(&store, &id).await;
    release_second.send(()).unwrap();
    let second = await_checkpoint(second).await;
    let after = accounting(&db, &store, &id).await;
    let after_due = lease_row(&store, &id).await;
    let immediate = CheckpointLease::claim(&store, &id, "other-fixture", 120)
        .await
        .unwrap();
    db.drop().await.unwrap();

    assert!(matches!(first, Ok(UsageCheckpointOutcome::Recorded(_))));
    assert_eq!(second, Err(SandboxStoreError::Conflict));
    assert_interval(&before, &winner, observed_second(&lease));
    assert_due(&due, lease.observed_at);
    assert_eq!(after, winner);
    assert_eq!(after_due, due);
    assert!(immediate.is_none());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn takeover_after_evidence_was_written_aborts_the_whole_checkpoint() {
    let (db, store, id) = checkpoint_fixture(true, None).await;
    let source = authority(&store, &id).await;
    let old = CheckpointLease::claim(&store, &id, "same-holder-fixture", 120)
        .await
        .unwrap()
        .unwrap();
    let before = accounting(&db, &store, &id).await;
    let original_lease = lease_row(&store, &id).await;
    let (worker, release) = start(&store, source.clone(), old, Point::EvidenceWritten).await;
    assert_eq!(accounting(&db, &store, &id).await, before);
    expire(&store, &id).await;
    let new = CheckpointLease::claim(&store, &id, "same-holder-fixture", 120)
        .await
        .unwrap()
        .unwrap();
    let successor = lease_row(&store, &id).await;
    release.send(()).unwrap();

    assert_eq!(
        await_checkpoint(worker).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(accounting(&db, &store, &id).await, before);
    assert_eq!(lease_row(&store, &id).await, successor);
    assert_eq!(
        successor.get_str("holder").unwrap(),
        original_lease.get_str("holder").unwrap()
    );
    assert_eq!(
        successor.get_i64("lease_generation").unwrap(),
        original_lease.get_i64("lease_generation").unwrap() + 1,
    );
    assert!(matches!(
        store.checkpoint_claimed(&source, &new, 120).await.unwrap(),
        UsageCheckpointOutcome::Recorded(_),
    ));
    let after = accounting(&db, &store, &id).await;
    let due = lease_row(&store, &id).await;
    db.drop().await.unwrap();
    assert_interval(&before, &after, observed_second(&new));
    assert_due(&due, new.observed_at);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cancelled_checkpoint_reclaims_without_an_extra_interval() {
    let (db, store, id) = checkpoint_fixture(true, None).await;
    let source = authority(&store, &id).await;
    let old = CheckpointLease::claim(&store, &id, "cancelled-fixture", 120)
        .await
        .unwrap()
        .unwrap();
    let before = accounting(&db, &store, &id).await;
    let original_lease = lease_row(&store, &id).await;
    let (worker, _release) = start(&store, source.clone(), old, Point::EvidenceWritten).await;
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert_eq!(accounting(&db, &store, &id).await, before);
    assert_eq!(lease_row(&store, &id).await, original_lease);
    assert!(
        CheckpointLease::claim(&store, &id, "replacement-fixture", 120)
            .await
            .unwrap()
            .is_none()
    );
    expire(&store, &id).await;
    let new = CheckpointLease::claim(&store, &id, "replacement-fixture", 120)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        tokio::time::timeout(
            Duration::from_secs(15),
            store.checkpoint_claimed(&source, &new, 120),
        )
        .await
        .expect("replacement checkpoint settled")
        .unwrap(),
        UsageCheckpointOutcome::Recorded(_),
    ));
    let after = accounting(&db, &store, &id).await;
    let due = lease_row(&store, &id).await;
    db.drop().await.unwrap();
    assert_interval(&before, &after, observed_second(&new));
    assert_due(&due, new.observed_at);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn renewed_and_lost_leases_are_observed_in_flight() {
    let (observer, mut renewals) = renewal::observe();
    let (db, store, id) = checkpoint_fixture(true, Some(observer)).await;
    for expire_first in [false, true] {
        let old = Arc::new(
            CheckpointLease::claim(&store, &id, "renewal-fixture", 120)
                .await
                .unwrap()
                .unwrap(),
        );
        let original = lease_row(&store, &id).await;
        let original_deadline = original
            .get_datetime("lease_until")
            .unwrap()
            .timestamp_millis();
        let before = accounting(&db, &store, &id).await;
        let (worker, release) = start(
            &store,
            authority(&store, &id).await,
            old.clone(),
            Point::LeaseRead,
        )
        .await;

        if expire_first {
            expire(&store, &id).await;
        }
        // Observe the actual MongoDB update response before releasing the transaction.
        let matched = tokio::time::timeout(Duration::from_secs(20), renewals.recv())
            .await
            .expect("in-flight renewal completed")
            .expect("renewal observer is active")
            .expect("MongoDB returned the renewal match count");
        assert_eq!(matched, if expire_first { 0 } else { 1 });
        let pending_lease = lease_row(&store, &id).await;
        if !expire_first {
            assert!(
                pending_lease
                    .get_datetime("lease_until")
                    .unwrap()
                    .timestamp_millis()
                    > original_deadline
            );
        }
        assert_eq!(
            pending_lease.get_i64("lease_generation").unwrap(),
            original.get_i64("lease_generation").unwrap()
        );
        assert_eq!(
            pending_lease.get_datetime("next_due_at").unwrap(),
            original.get_datetime("next_due_at").unwrap()
        );
        assert_eq!(accounting(&db, &store, &id).await, before);
        release.send(()).unwrap();

        let result = await_checkpoint(worker).await;
        let after = accounting(&db, &store, &id).await;
        let due = lease_row(&store, &id).await;
        if expire_first {
            assert_eq!(
                pending_lease
                    .get_datetime("lease_until")
                    .unwrap()
                    .timestamp_millis(),
                0
            );
            assert_eq!(result, Err(SandboxStoreError::Conflict));
            assert_eq!(after, before);
            assert_eq!(due, pending_lease);
        } else {
            assert!(matches!(result, Ok(UsageCheckpointOutcome::Recorded(_))));
            assert_interval(&before, &after, observed_second(&old));
            assert_due(&due, old.observed_at);
            // Set up a second, independently expired attempt without waiting for cadence.
            let updated = checkpoint_lease::collection(&store)
                .update_one(
                    doc! {"_id": &id},
                    doc! {"$set": {
                        "lease_until": DateTime::from_millis(0),
                        "next_due_at": DateTime::from_millis(0),
                    }},
                )
                .await
                .unwrap();
            assert_eq!(updated.matched_count, 1);
        }
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lifecycle_commit_during_claim_preserves_the_final_compute_interval() {
    let (db, store, id) = checkpoint_fixture(true, None).await;
    let source = authority(&store, &id).await;
    let before = accounting(&db, &store, &id).await;
    let ended_at = before.state.last_observed_at + 60;
    let (expected, failed) = failed_sandbox(&store, &id, ended_at).await;
    let old = CheckpointLease::claim(&store, &id, "pre-transition-fixture", 120)
        .await
        .unwrap()
        .unwrap();
    let original_lease = lease_row(&store, &id).await;
    let (worker, release) = start(&store, source, old, Point::LeaseRead).await;
    store.save_sandbox(expected, failed).await.unwrap();
    let committed = accounting(&db, &store, &id).await;
    release.send(()).unwrap();
    let result = await_checkpoint(worker).await;
    let after = accounting(&db, &store, &id).await;
    let due = lease_row(&store, &id).await;
    db.drop().await.unwrap();

    assert!(matches!(
        result,
        Ok(UsageCheckpointOutcome::Superseded) | Err(SandboxStoreError::Conflict)
    ));
    assert_interval(&before, &committed, ended_at);
    assert_eq!(committed.state.status, "failed");
    assert_eq!(committed.state.totals.uptime_seconds, 60);
    assert_eq!(committed.state.totals.cpu_millis_seconds, 60 * 1_000);
    assert_eq!(committed.state.totals.memory_mib_seconds, 60 * 2_048);
    assert_eq!(after, committed);
    assert_eq!(due, original_lease);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lifecycle_commit_after_checkpoint_accounts_only_the_remaining_interval() {
    let (db, store, id) = checkpoint_fixture(true, None).await;
    let source = authority(&store, &id).await;
    let before = accounting(&db, &store, &id).await;
    let lease = Arc::new(
        CheckpointLease::claim(&store, &id, "pre-transition-fixture", 120)
            .await
            .unwrap()
            .unwrap(),
    );
    let checkpoint_end = observed_second(&lease);
    let lifecycle_end = checkpoint_end + 60;
    let (expected, failed) = failed_sandbox(&store, &id, lifecycle_end).await;

    let (worker, release) = start(&store, source, lease.clone(), Point::EvidenceWritten).await;
    assert_eq!(accounting(&db, &store, &id).await, before);
    release.send(()).unwrap();
    assert!(matches!(
        await_checkpoint(worker).await,
        Ok(UsageCheckpointOutcome::Recorded(_))
    ));
    let checkpoint = accounting(&db, &store, &id).await;
    store.save_sandbox(expected, failed).await.unwrap();
    let after = accounting(&db, &store, &id).await;
    let due = lease_row(&store, &id).await;
    db.drop().await.unwrap();

    assert_interval(&before, &checkpoint, checkpoint_end);
    assert_interval(&checkpoint, &after, lifecycle_end);
    assert_eq!(after.state.status, "failed");
    assert!(!after.state.allocation.running);
    assert_eq!(
        after.state.totals.uptime_seconds - checkpoint.state.totals.uptime_seconds,
        60
    );
    assert_due(&due, lease.observed_at);
}

async fn failed_sandbox(store: &MongoSandboxStore, id: &str, ended_at: u64) -> (u64, Sandbox) {
    let mut sandbox = store
        .get_sandbox(&layer2_core::SandboxId(id.into()))
        .await
        .unwrap()
        .unwrap();
    let expected = sandbox.revision;
    let at = layer2_core::rfc3339_at(std::time::UNIX_EPOCH + Duration::from_secs(ended_at));
    assert_eq!(timestamp(&at).unwrap(), ended_at);
    sandbox
        .transition(
            SandboxStatus::Failed,
            at,
            Some(TypedFailure {
                class: "fixture".into(),
                detail: "synthetic runtime failure".into(),
            }),
        )
        .unwrap();
    (expected, sandbox)
}
