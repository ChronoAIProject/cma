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
            seed_accepted_mint(
                &fixture.database,
                &fixture.parent,
                "mint_00000000-0000-4000-8000-000000000033",
            )
            .await;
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_settles_all_sources_and_retries_only_remaining_exact_keys() {
    use crate::store::outbox_debts::{CredentialTarget, DebtPayload};
    use layer2_core::rfc3339_at;
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxStatus, TypedFailure};
    use mongodb::bson::{doc, Document};
    use std::time::SystemTime;

    let fixture = SealedFixture::open("credential_sources").await;
    let mut parent = fixture.parent.clone();
    let now = SystemTime::now();
    let now_ms = DateTime::now().timestamp_millis();
    parent.status = SandboxStatus::Failed;
    parent.failure = Some(TypedFailure {
        class: "provisioning_failed".into(),
        detail: "synthetic migrated failure".into(),
    });
    parent.work.next_fence = 2;
    parent.credential.delivered = true;
    parent.credential.key_generation = 2;
    parent.credential.current = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "fixture-current-key".into(),
        provider_state_version: 1,
        issued_at: rfc3339_at(now),
        expires_at: rfc3339_at(now + Duration::from_secs(3_600)),
        grant_fingerprint: "a".repeat(64),
    });
    let mut pending = parent.credential.current.clone().unwrap();
    pending.generation = 2;
    pending.provider_key_id = "fixture-pending-key".into();
    parent.credential.pending = Some(pending);
    parent
        .credential
        .queue_revoke("fixture-earlier-key".into(), rfc3339_at(now));
    parent.revision += 1;
    fixture
        .store
        .save_sandbox(fixture.parent.revision, parent.clone())
        .await
        .unwrap();
    seed_accepted_mint(
        &fixture.database,
        &parent,
        "mint_00000000-0000-4000-8000-000000000034",
    )
    .await;
    let shard = sandbox_shard_id(parent.id.as_str());
    fixture
        .database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! { "_id": parent.id.as_str() },
            doc! { "$set": { "owner_slot_released": true, "shard_id": i32::from(shard) } },
        )
        .await
        .unwrap();
    fixture.database.collection::<Document>("sandbox_credentials").insert_one(doc! {
        "_id": "fixture-custody-entry", "sandbox_id": parent.id.as_str(), "owner": parent.owner.as_str(),
        "provider_key_id": "fixture-custody-key", "generation": 3_i64,
    }).await.unwrap();
    let prior_keys = vec![
        "fixture-custody-key".to_owned(),
        "fixture-earlier-key".into(),
        "fixture-pending-key".into(),
    ];
    let prior_key = cma_service_migrations::atomic_lifecycle::debt_key(
        parent.id.as_str(),
        CompensationDebtKind::CredentialRevoke.as_str(),
        1,
    );
    // U4 recorded these key IDs under the original lease-less release fence.
    fixture
        .database
        .collection::<Document>("outbox_debts")
        .insert_one(doc! {
            "_id": &prior_key, "debt_key": &prior_key, "sandbox_id": parent.id.as_str(),
            "owner_id": parent.owner.as_str(), "kind": "credential_revoke", "op_fence": 1_i64,
            "status": "pending", "payload": { "legacy_provider_key_ids": &prior_keys },
            "attempts": 0_i32, "next_attempt_at_ms": now_ms, "created_at_ms": now_ms,
            "shard_id": i32::from(shard),
        })
        .await
        .unwrap();
    let outbox = fixture.store.outbox_debts();

    let receipt = fixture.seal().await;
    let sealed = fixture.snapshot().await;
    assert!(sealed.parent.get_bool("owner_slot_released").unwrap());
    let buckets = [sandbox_shard_id(parent.id.as_str())];
    let now_ms = DateTime::now().timestamp_millis();
    let debts = outbox.due_in(&buckets, now_ms, 8).await.unwrap();
    let prior = debts
        .iter()
        .find(|debt| debt.debt_key == prior_key)
        .unwrap();
    let fresh = debts
        .iter()
        .find(|debt| {
            debt.kind == CompensationDebtKind::CredentialRevoke && debt.debt_key != prior_key
        })
        .unwrap();
    assert_eq!(prior.origin_fence, Some(1));
    assert_eq!(
        prior.payload,
        DebtPayload::MigratedCredential {
            mint: None,
            key_ids: prior_keys,
            unobserved: false,
        }
    );
    assert_eq!(fresh.origin_fence, Some(receipt.op_fence));
    let DebtPayload::Credentials(targets) = &fresh.payload else {
        panic!("seal must add the exact mint and current key");
    };
    assert_eq!(targets.len(), 2);
    assert!(targets.contains(&CredentialTarget::Key {
        provider_identity: "a".repeat(64),
        provider_key_id: "fixture-current-key".into(),
    }));
    assert!(targets.contains(&CredentialTarget::Mint {
        mint_op_id: "mint_00000000-0000-4000-8000-000000000034".into(),
        provider_identity: "a".repeat(64),
        request_digest: "b".repeat(64),
    }));
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(fresh, "fixture-active-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("the active key group must be claimable");
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-current-key-confirmed".into()
                },
                now_ms
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );

    let peer =
        crate::store::MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
            .await
            .unwrap();
    let retry = peer
        .outbox_debts()
        .due_in(&buckets, now_ms, 8)
        .await
        .unwrap();
    let remaining: Vec<_> = retry
        .iter()
        .filter(|debt| debt.kind == CompensationDebtKind::CredentialRevoke)
        .collect();
    assert_eq!(remaining, [prior]);
    assert_eq!(
        peer.seal_retirement(&fixture.request("fixture-credential-successor"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    let after = fixture.snapshot().await;
    assert_eq!(after.parent, sealed.parent);
    assert_eq!(after.hierarchy, sealed.hierarchy);
    assert_eq!(after.quota, sealed.quota);
    fixture.database.drop().await.unwrap();
}
