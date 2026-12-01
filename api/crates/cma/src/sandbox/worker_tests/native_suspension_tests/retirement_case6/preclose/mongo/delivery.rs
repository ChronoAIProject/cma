use super::SealedFixture;
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::support::seed_accepted_mint;
use crate::store::outbox_debts::{AttemptError, AttemptResult, ClaimOutcome, WriteDisposition};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::DateTime;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn recovered_dispatch_resumes_graceful_stop_through_capture_outage() {
    for use_credential in [false, true] {
        let fixture = SealedFixture::open("retry_delivery").await;
        if use_credential {
            seed_accepted_mint(&fixture.database, &fixture.parent, "fixture-delivery-mint").await;
        }
        let receipt = fixture.seal().await;
        let target = RetireTarget {
            sandbox_id: &receipt.sandbox_id,
            owner: &receipt.owner,
            op_id: &receipt.op_id,
            write_fence: receipt.op_fence,
        };
        let sealed = fixture.snapshot().await;
        let outbox = fixture.store.outbox_debts();
        let now = DateTime::now().timestamp_millis();
        let buckets = [sandbox_shard_id(fixture.parent.id.as_str())];
        let initial = outbox.due_in(&buckets, now, 4).await.unwrap();
        assert_eq!(initial.len(), 1 + usize::from(use_credential));
        let kind = if use_credential {
            CompensationDebtKind::CredentialRevoke
        } else {
            CompensationDebtKind::HomeStorageRelease
        };
        let candidate = initial
            .iter()
            .find(|candidate| candidate.kind == kind)
            .unwrap();
        let ClaimOutcome::Claimed(first) = outbox
            .claim_in(candidate, "fixture-interrupted-worker", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("initial worker must claim the original obligation");
        };
        assert_eq!(
            outbox
                .finish_claim(
                    &first,
                    AttemptResult::Retry {
                        next_attempt_at_ms: now + 500,
                        error: AttemptError::ProofUnavailable,
                    },
                    now
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        let retried = fixture.snapshot().await;
        assert_eq!(sealed.parent, retried.parent);
        assert_eq!(sealed.hierarchy, retried.hierarchy);
        assert_eq!(sealed.quota, retried.quota);
        assert_eq!(
            fixture
                .store
                .publish_retirement(&target, now, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending,
        );
        assert!(!outbox
            .due_in(&buckets, now, 4)
            .await
            .unwrap()
            .iter()
            .any(|row| row.debt_key == candidate.debt_key));
        tokio::time::sleep(Duration::from_millis(600)).await;
        let now = DateTime::now().timestamp_millis();
        let next = outbox.due_in(&buckets, now, 4).await.unwrap();
        let same = next
            .iter()
            .find(|row| row.debt_key == candidate.debt_key)
            .unwrap();
        assert_eq!(same.payload, candidate.payload);
        assert_eq!(same.origin_fence, candidate.origin_fence);
        assert_eq!(same.attempts, candidate.attempts + 1);
        let ClaimOutcome::Claimed(replacement) = outbox
            .claim_in(same, "fixture-replacement-worker", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("replacement worker must claim the same obligation");
        };
        let proof = || AttemptResult::Settled {
            evidence_id: "fixture-qualified-retry".into(),
        };
        assert_eq!(
            outbox.finish_claim(&first, proof(), now).await.unwrap(),
            WriteDisposition::Superseded
        );
        assert_eq!(
            outbox
                .finish_claim(&replacement, proof(), now)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        assert_eq!(
            fixture
                .store
                .seal_retirement(&fixture.request("fixture-replacement-worker"))
                .await
                .unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
        assert_eq!(fixture.snapshot().await.hierarchy, sealed.hierarchy);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_delivery_is_bounded_and_survives_authority_cancellation() {
    let fixture = SealedFixture::open("delivery_custody").await;
    let receipt = fixture.seal().await;
    let sealed = fixture.snapshot().await;
    let outbox = fixture.store.outbox_debts();
    let buckets = [sandbox_shard_id(fixture.parent.id.as_str())];
    let now = DateTime::now().timestamp_millis();
    let rows = outbox.due_in(&buckets, now, 2).await.unwrap();
    let [home] = rows.as_slice() else {
        panic!("one original home debt");
    };
    let ClaimOutcome::Claimed(first) = outbox
        .claim_in(home, "fixture-cancelled-owner", now, now + 1_500)
        .await
        .unwrap()
    else {
        panic!("first Manager must hold the original debt");
    };
    assert_eq!(
        outbox
            .claim_in(home, "fixture-survivor", now, now + 60_000)
            .await
            .unwrap(),
        ClaimOutcome::Superseded,
    );
    assert_eq!(
        fixture
            .store
            .seal_retirement(&fixture.request("fixture-survivor"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    let readback = fixture.snapshot().await;
    assert_eq!(sealed.hierarchy, readback.hierarchy);
    assert_eq!(sealed.parent, readback.parent);
    assert_eq!(sealed.quota, readback.quota);
    assert_eq!(readback.debts[0].get_str("status").unwrap(), "pending");
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    let now = DateTime::now().timestamp_millis();
    let rows = outbox.due_in(&buckets, now, 2).await.unwrap();
    let [recovered] = rows.as_slice() else {
        panic!("survivor must see the retained debt");
    };
    assert_eq!(recovered.debt_key, home.debt_key);
    assert_eq!(recovered.payload, home.payload);
    let ClaimOutcome::Claimed(next) = outbox
        .claim_in(recovered, "fixture-survivor", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("expired claim must be recoverable");
    };
    assert!(next.revision > first.revision);
    let proof = || AttemptResult::Settled {
        evidence_id: "fixture-current-owner-result".into(),
    };
    assert_eq!(
        outbox.finish_claim(&first, proof(), now).await.unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(
        outbox.finish_claim(&next, proof(), now).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_survives_ordinary_parent_save_and_lease_renewal() {
    use layer2_core::sandbox::store::SandboxStore;
    let fixture = SealedFixture::open("delivery_parent_save").await;
    let receipt = fixture.seal().await;
    let committed = fixture.snapshot().await;
    let mut stale_parent = fixture.parent.clone();
    stale_parent.revision += 1;
    assert!(fixture
        .store
        .save_sandbox(fixture.parent.revision, stale_parent)
        .await
        .is_err());
    assert_eq!(fixture.snapshot().await, committed);
    assert_eq!(
        fixture
            .store
            .seal_retirement(&fixture.request("fixture-renewing-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}
