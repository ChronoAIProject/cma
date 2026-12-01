use super::*;
use crate::store::agent_log_integrity::{parse_integrity, INTEGRITY_FIELD, QUARANTINE_FIELD};
use crate::store::agent_log_telemetry::{self as scans, ScanCaller};
use crate::store::mongo_read_telemetry as reads;
use layer2_core::sandbox::lifecycle::MajorOpKind;

mod exclusions;
mod fixture;
mod recovery;
mod refusals;
mod repeated;
mod startup_hold_tests;
use fixture::{repeated_retry, retry, Fixture};
const CALLER: ScanCaller = ScanCaller::WorkerPublication(MajorOpKind::StopAgent);

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn close_retry_matches_full_publication_and_bounds_checkouts_and_scans() {
    for history in [1_000, 9_990] {
        let mut f = Fixture::new(history).await;
        let before_row = f.row().await;
        let publication = repeated_retry(&f.store, retry(&f.agent)).await;
        f.store = f.store.with_bounded_close_retries(false);
        let start = f.checkouts.load(Ordering::SeqCst);
        let baseline = scans::isolated_test(reads::isolated_test(async {
            f.store
                .commit_agent_work_repeated_failure(publication.clone(), None)
                .await
                .unwrap();
            assert_eq!(scans::snapshot(CALLER, true)[0], 1);
            reads::snapshot(AGENT_LOG)
        }))
        .await;
        let original_checkouts = f.checkouts.load(Ordering::SeqCst) - start;
        let expected = f.row().await;
        f.reset(before_row).await;
        f.store = f.store.with_bounded_close_retries(true);
        let start = f.checkouts.load(Ordering::SeqCst);
        let bounded = scans::isolated_test(reads::isolated_test(async {
            f.store
                .commit_agent_work_repeated_failure(publication, None)
                .await
                .unwrap();
            assert_eq!(scans::snapshot(CALLER, true)[0], 0);
            reads::snapshot(AGENT_LOG)
        }))
        .await;
        let checkouts = f.checkouts.load(Ordering::SeqCst) - start;
        assert_eq!(
            f.row().await,
            expected,
            "identical durable publication and integrity"
        );
        assert_eq!(bounded[2], 1, "only the exact proof tail is consumed");
        assert!(checkouts < original_checkouts);
        assert_eq!(baseline[2], history);
        eprintln!("close_retry history={history} original_checkouts={original_checkouts} bounded_checkouts={checkouts} original_log_documents={} bounded_log_documents={} original_bytes={} bounded_bytes={}", baseline[2], bounded[2], baseline[3], bounded[3]);
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn close_retry_untrusted_or_disabled_fallbacks_keep_complete_validation() {
    for mode in [
        "off",
        "cohort_off",
        "missing",
        "stale",
        "unsupported",
        "semantic_untrusted",
    ] {
        let mut f = Fixture::new(500).await;
        match mode {
            "off" => f.store = f.store.with_bounded_close_retries(false),
            "cohort_off" => f.store.bounded_admission_agents.clear(),
            "missing" => f.change(doc! { "$unset": { INTEGRITY_FIELD: "" }}).await,
            "stale" => f.change(doc! { "$inc": { "agent_log_integrity_v1.bound_agent_revision": -1_i64 }}).await,
            "unsupported" => f.change(doc! { "$set": { "agent_log_integrity_v1.format": 2_i64 }}).await,
            "semantic_untrusted" => f.change(doc! { "$set": { "agent_log_integrity_v1.semantic_checkpoint_v1.valid": false }}).await,
            _ => unreachable!(),
        }
        let publication = repeated_retry(&f.store, retry(&f.agent)).await;
        let start = f.checkouts.load(Ordering::SeqCst);
        let consumed = scans::isolated_test(reads::isolated_test(async {
            f.store
                .commit_agent_work_repeated_failure(publication, None)
                .await
                .unwrap();
            assert_eq!(scans::snapshot(CALLER, true)[0], 1, "{mode}");
            reads::snapshot(AGENT_LOG)
        }))
        .await;
        let checkouts = f.checkouts.load(Ordering::SeqCst) - start;
        eprintln!(
            "close_retry fallback={mode} checkouts={checkouts} log_documents={} bytes={}",
            consumed[2], consumed[3]
        );
        assert_eq!(
            f.store.get_agent(&f.agent.id).await.unwrap(),
            Some(retry(&f.agent).agent)
        );
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_close_claim_refuses_foreign_and_stale_owners_before_takeover() {
    use layer2_core::agent_ownership::{OwnershipStore, WorkScope, PROTOCOL_VERSION};
    use layer2_core::seconds_from_rfc3339;

    let mut f = Fixture::new(100).await;
    f.stop_maintenance().await;
    let id = &f.agent.id;
    let owner = f.coordinator.acquire(id).await.unwrap().unwrap();
    let buckets = [layer2_core::sandbox_shard_id(f.agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = UNIX_EPOCH + Duration::from_secs(seconds_from_rfc3339(MINUTE).unwrap());
    let candidates = f
        .scoped
        .due_scoped_agent_controls(&scope, now, 2, &Default::default())
        .await
        .unwrap();
    assert_eq!(candidates.len(), 1);
    let candidate = &candidates[0];
    let mut foreign_candidate = candidate.clone();
    foreign_candidate.placement_revision += 1;
    let first = f.agent.operation_lease().unwrap();
    let first_row = f.row().await;
    assert!(owner
        .run(
            f.scoped
                .claim_scoped_agent_control(&scope, &foreign_candidate, now)
        )
        .await
        .unwrap()
        .unwrap()
        .is_none());
    assert!(f
        .scoped
        .claim_scoped_agent_control(&scope, candidate, now)
        .await
        .unwrap()
        .is_none());
    assert_eq!(f.row().await, first_row);

    let (_, _, _, _, renewed, _, epoch) = owner
        .run(f.scoped.claim_scoped_agent_control(&scope, candidate, now))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(epoch, owner.token.epoch);
    assert_eq!(renewed.op_fence, first.op_fence);
    assert!(renewed.lease_until_ms >= first.lease_until_ms);
    let renewed_agent = f.readback.get_agent(id).await.unwrap().unwrap();
    assert_eq!(renewed_agent.operation_lease(), Some(&renewed));

    let replacement_store = f
        .store
        .clone()
        .enable_agent_ownership("replacement".into())
        .await
        .unwrap();
    let replacement_coordinator = fixture::register_member(&replacement_store, "replacement").await;
    assert!(replacement_coordinator.acquire(id).await.unwrap().is_none());
    let ownership = f.scoped.agent_ownership.as_ref().unwrap();
    ownership.heartbeat("worker", true).await.unwrap();
    ownership.release(&owner.token).await.unwrap();
    let replacement = replacement_coordinator.acquire(id).await.unwrap().unwrap();
    assert!(replacement.token.epoch > epoch);
    let new_scope = WorkScope {
        member_instance_id: "replacement",
        ..scope
    };
    assert!(replacement
        .run(replacement_store.claim_scoped_agent_control(&new_scope, candidate, now))
        .await
        .unwrap()
        .unwrap()
        .is_none());
    assert_eq!(f.readback.get_agent(id).await.unwrap(), Some(renewed_agent));

    f.expire(&renewed).await;
    let expired_row = f.row().await;
    assert!(matches!(
        owner
            .run(f.scoped.claim_scoped_agent_control(&scope, candidate, now))
            .await
            .unwrap(),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(f.row().await, expired_row);
    let (_, _, _, _, takeover, _, successor_epoch) = replacement
        .run(replacement_store.claim_scoped_agent_control(&new_scope, candidate, now))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(successor_epoch, replacement.token.epoch);
    assert_eq!(takeover.op_fence, renewed.op_fence + 1);
    assert_eq!(takeover.op_id, renewed.op_id);
    assert_eq!(takeover.originating_fence(), renewed.originating_fence());
    assert_eq!(takeover.deadline_at_ms, renewed.deadline_at_ms);
    let saved = f.readback.get_agent(id).await.unwrap().unwrap();
    assert_eq!(saved.operation_lease(), Some(&takeover));
    f.cleanup().await;
}
