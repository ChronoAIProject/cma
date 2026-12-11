use super::*;
use std::{cell::RefCell, time::Duration};
use tokio::sync::oneshot;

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
    lease: CheckpointLease,
    point: Point,
) -> (
    tokio::task::JoinHandle<Result<UsageCheckpointOutcome, SandboxStoreError>>,
    oneshot::Sender<()>,
) {
    let (entered, ready) = oneshot::channel();
    let (release, until_released) = oneshot::channel();
    let store = store.clone();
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
    checkpoint_lease::collection(store)
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"lease_until":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
}

async fn event_count(store: &MongoSandboxStore, id: &str) -> u64 {
    store
        .sandbox_usage_events
        .count_documents(doc! {"sandbox_id":id})
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn takeover_after_evidence_was_written_aborts_the_whole_checkpoint() {
    let (db, store, id) = fixture().await;
    let source = authority(&store, &id).await;
    let old = CheckpointLease::claim(&store, &id, "old", 120)
        .await
        .unwrap()
        .unwrap();
    let before = event_count(&store, &id).await;
    let (worker, release) = start(&store, source.clone(), old, Point::EvidenceWritten).await;
    expire(&store, &id).await;
    let new = CheckpointLease::claim(&store, &id, "new", 120)
        .await
        .unwrap()
        .unwrap();
    release.send(()).unwrap();
    assert_eq!(worker.await.unwrap(), Err(SandboxStoreError::Conflict));
    assert_eq!(event_count(&store, &id).await, before);
    assert!(matches!(
        store.checkpoint_claimed(&source, &new, 120).await.unwrap(),
        UsageCheckpointOutcome::Recorded(_)
    ));
    assert_eq!(event_count(&store, &id).await, before + 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cancelled_checkpoint_reclaims_without_an_extra_interval() {
    let (db, store, id) = fixture().await;
    let source = authority(&store, &id).await;
    let old = CheckpointLease::claim(&store, &id, "old", 120)
        .await
        .unwrap()
        .unwrap();
    let before = event_count(&store, &id).await;
    let (worker, _release) = start(&store, source.clone(), old, Point::EvidenceWritten).await;
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert_eq!(event_count(&store, &id).await, before);
    assert!(CheckpointLease::claim(&store, &id, "new", 120)
        .await
        .unwrap()
        .is_none());
    expire(&store, &id).await;
    let new = CheckpointLease::claim(&store, &id, "new", 120)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.checkpoint_claimed(&source, &new, 120).await.unwrap(),
        UsageCheckpointOutcome::Recorded(_)
    ));
    assert_eq!(event_count(&store, &id).await, before + 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn renewed_and_lost_leases_are_observed_in_flight() {
    let (db, store, id) = fixture().await;
    for expire_first in [false, true] {
        let old = CheckpointLease::claim(&store, &id, "old", 120)
            .await
            .unwrap()
            .unwrap();
        let leases = checkpoint_lease::collection(&store);
        let original_deadline = leases
            .find_one(doc! {"_id":&id})
            .await
            .unwrap()
            .unwrap()
            .get_datetime("lease_until")
            .unwrap()
            .timestamp_millis();
        let before = event_count(&store, &id).await;
        let (worker, release) =
            start(&store, authority(&store, &id).await, old, Point::LeaseRead).await;
        if expire_first {
            expire(&store, &id).await;
        }
        // Exercise the production worker's first ten-second renewal tick.
        tokio::time::sleep(Duration::from_secs(checkpoint_lease::RENEW_SECONDS + 1)).await;
        let row = leases.find_one(doc! {"_id":&id}).await.unwrap().unwrap();
        let deadline = row.get_datetime("lease_until").unwrap().timestamp_millis();
        if expire_first {
            assert_eq!(deadline, 0);
        } else {
            assert!(deadline > original_deadline);
        }
        release.send(()).unwrap();
        let result = worker.await.unwrap();
        if expire_first {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
            assert_eq!(event_count(&store, &id).await, before);
        } else {
            assert!(matches!(
                result.unwrap(),
                UsageCheckpointOutcome::Recorded(_)
            ));
            assert_eq!(event_count(&store, &id).await, before + 1);
            leases.update_one(doc! {"_id":&id}, doc! {"$set":{
                "lease_until":DateTime::from_millis(0),"next_due_at":DateTime::from_millis(0),
            }}).await.unwrap();
        }
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lifecycle_commit_during_claim_preserves_the_final_compute_interval() {
    use layer2_core::sandbox::TypedFailure;
    let (db, store, id) = fixture().await;
    let source = authority(&store, &id).await;
    let sandbox_id = layer2_core::SandboxId(id.clone());
    let mut failed = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    let expected = failed.revision;
    let start_second = layer2_core::sandbox_usage::timestamp(&failed.created_at).unwrap();
    let transition =
        layer2_core::rfc3339_at(std::time::UNIX_EPOCH + Duration::from_secs(start_second + 60));
    failed
        .transition(
            SandboxStatus::Failed,
            transition,
            Some(TypedFailure {
                class: "fixture".into(),
                detail: "synthetic runtime failure".into(),
            }),
        )
        .unwrap();
    let old = CheckpointLease::claim(&store, &id, "old", 120)
        .await
        .unwrap()
        .unwrap();
    let (worker, release) = start(&store, source, old, Point::LeaseRead).await;
    store.save_sandbox(expected, failed).await.unwrap();
    release.send(()).unwrap();
    assert!(matches!(
        worker.await.unwrap(),
        Ok(UsageCheckpointOutcome::Superseded) | Err(SandboxStoreError::Conflict)
    ));
    let row = store
        .sandbox_usage
        .find_one(doc! {"_id":&id})
        .await
        .unwrap()
        .unwrap();
    let usage = read_state(&row).unwrap();
    assert_eq!(usage.status, "failed");
    assert_eq!(usage.totals.uptime_seconds, 60);
    assert_eq!(usage.totals.cpu_millis_seconds, 60 * 1_000);
    assert_eq!(usage.totals.memory_mib_seconds, 60 * 2_048);
    assert_eq!(event_count(&store, &id).await, 2);
    db.drop().await.unwrap();
}
