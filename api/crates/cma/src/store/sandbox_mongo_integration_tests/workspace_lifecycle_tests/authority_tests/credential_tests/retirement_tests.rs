use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::IssuanceIdentity;
use crate::store::outbox_debts::{CredentialTarget, DebtPayload};
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};

async fn start_teardown(f: &Fixture) {
    let mut row = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    let revision = row.revision;
    row.work.step = SandboxWorkStep::TeardownRuntime;
    row.revision += 1;
    f.store.save_sandbox(revision, row).await.unwrap();
}

async fn set_issuance_marker(f: &Fixture, marker: Option<i64>) {
    let update = match marker {
        Some(value) => doc! {"$set":{"credential_issuance_fence":value}},
        None => doc! {"$unset":{"credential_issuance_fence":""}},
    };
    assert_eq!(
        Kind::Sandbox
            .rows(&f.store)
            .update_one(
                doc! {"_id":f.claim.id.as_str(),"owner":f.claim.owner.as_str()},
                update
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_retains_unresolved_issuance_before_and_after_late_result() {
    let mut f = Fixture::new("retirement_unknown_mint").await;
    let issuing = f.issue(1);
    let mint = f.prepare().await;
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        panic!("retirement must preserve the dispatched mint identity");
    };
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-unresolved-mint",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal while the mint result is unresolved");
    };
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let successor = peer(&f.name).await;
    let original = successor.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(original.status, SandboxStatus::Retiring);
    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let key = DeterministicKeyTree::new(f.claim.id.as_str(), request.op_id, receipt.op_fence)
        .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    let expected = DebtPayload::Credentials(vec![CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    }]);
    for late_result in [None, Some((mint, issuing))] {
        if let Some((mint, issuing)) = late_result {
            accepted(mint);
            assert!(!matches!(issuing.await.unwrap(), Ok(Ok(_))));
        }
        let due = successor
            .outbox_debts()
            .due_in(&[shard], now_ms, 10)
            .await
            .unwrap();
        assert_eq!(due.len(), 1);
        let debt = &due[0];
        assert_eq!(debt.debt_key, key);
        assert_eq!(debt.owner_id, f.claim.owner);
        assert_eq!(debt.origin_fence, Some(receipt.op_fence));
        assert_eq!(debt.payload, expected);
        assert_eq!(
            successor
                .publish_retirement(&target, now_ms, Duration::ZERO)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        let blocked = successor.get_sandbox(&f.claim.id).await.unwrap().unwrap();
        assert_eq!(blocked, original);
        assert!(blocked.purge_after.is_none());
        assert_eq!(
            f.custody.issuance(&blocked).await.unwrap().as_ref(),
            Some(&intent)
        );
        assert!(f.custody.list(&f.claim.id).await.unwrap().is_empty());
    }
    assert_eq!(
        successor
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_receipt_releases_quota_and_survives_worker_replacement() {
    use crate::outbox::credential::{CredentialFailure, CredentialRetirement};
    use crate::store::outbox_debts::{AttemptError, AttemptResult, ClaimOutcome, WriteDisposition};
    use layer2_core::OutboxStatus;

    let mut f = Fixture::new("retirement_receipt").await;
    let issuing = f.issue(1);
    f.prepare().await.respond(503, "");
    assert!(matches!(
        issuing.await.unwrap(),
        Ok(Err(CredentialError::Uncertain))
    ));
    let mint_requests = f.peer.count();
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let IssuanceIdentity::Prepared {
        request_digest,
        provider_identity,
    } = &intent.identity
    else {
        panic!("retirement receipt requires an exact mint identity");
    };
    let before = f.store.owner_capacity(&f.claim.owner).await.unwrap();
    assert_eq!(before.counts, [(SandboxStatus::Provisioning, 1)]);
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-receipt",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal the uncertain mint");
    };
    let independent = peer(&f.name).await;
    let quota = independent.owner_capacity(&f.claim.owner).await.unwrap();
    assert!(quota.counts.is_empty());
    assert_eq!(quota.retiring_released, 1);
    assert_eq!(f.peer.count(), mint_requests);

    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let outbox = independent.outbox_debts();
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [debt] = due.as_slice() else {
        panic!("the sealed mint must have one debt");
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    };
    assert_eq!(debt.payload, DebtPayload::Credentials(vec![mint.clone()]));
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-replacement-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("the replacement worker must claim the exact mint debt");
    };
    let target = RetireTarget {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    for owner_matches in [false, true] {
        let issuer = f.issuer.clone();
        let mint = mint.clone();
        let owner = f.claim.owner.clone();
        let running = tokio::spawn(async move {
            CredentialRetirement {
                issuer: &issuer,
                grants: &Tokens,
                exact_keys: None,
            }
            .retire_credential(&owner, &mint, None, &|| true)
            .await
        });
        let lookup = f.peer.next().await;
        assert_eq!(lookup.method, axum::http::Method::GET);
        assert_eq!(
            lookup.uri.path(),
            format!(
                "/api/v1/api-key-issuances/{}/retirement",
                intent.operation_id
            )
        );
        assert_eq!(
            lookup.uri.query(),
            Some(format!("request_sha256={request_digest}").as_str())
        );
        let receipt_owner = if owner_matches {
            f.claim.owner.as_str()
        } else {
            "fixture-foreign-owner"
        };
        lookup.json(json!({
            "operation_id": intent.operation_id, "owner": receipt_owner,
            "request_sha256": request_digest, "receipt_id": "provider-retirement-receipt",
            "revision": 1, "state": "revoked", "key_id": "fixture-key-id"
        }));
        let observed = running.await.unwrap();
        if owner_matches {
            let evidence_id = observed.unwrap();
            assert_eq!(evidence_id.len(), 64);
            assert_eq!(
                outbox
                    .finish_claim(&claim, AttemptResult::Settled { evidence_id }, now_ms)
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Settled)
            );
        } else {
            assert_eq!(
                observed,
                Err(CredentialFailure::Permanent(
                    AttemptError::AuthorityMismatch
                ))
            );
            assert_eq!(
                independent
                    .publish_retirement(&target, now_ms, Duration::ZERO)
                    .await
                    .unwrap(),
                RetirementPublication::Pending
            );
        }
    }
    let reopened = peer(&f.name).await;
    let RetirementPublication::Retired { purge_after } = reopened
        .publish_retirement(&target, now_ms, Duration::ZERO)
        .await
        .unwrap()
    else {
        panic!("the exact provider receipt must release terminal publication");
    };
    let saved = reopened.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(saved.status, SandboxStatus::Retired);
    assert_eq!(saved.purge_after.as_deref(), Some(purge_after.as_str()));
    assert_eq!(
        reopened
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after
        }
    );
    assert_eq!(f.peer.count(), mint_requests + 2);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_settles_independent_queued_debt_before_teardown() {
    let mut f = Fixture::new("retirement_queued_debt").await;
    let (worker, _) = retirement_fixture::begin(&f).await;
    start_teardown(&f).await;
    f.custody
        .queue_revocation(crate::sandbox::CredentialRevocation {
            sandbox_id: f.claim.id.clone(),
            owner: f.claim.owner.clone(),
            provider_key_id: "queued-key".into(),
        })
        .await
        .unwrap();
    for fail in [true, false] {
        let id = f.claim.id.clone();
        let runner = worker.clone();
        let running = tokio::spawn(async move { runner.run_one(&id, SystemTime::now()).await });
        let request = f.peer.next().await;
        assert_eq!(request.uri.path(), "/api/v1/api-keys/queued-key");
        request.respond(if fail { 503 } else { 204 }, "");
        running.await.unwrap().unwrap();
        let mut row = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
        assert_eq!(
            row.work.step,
            if fail {
                SandboxWorkStep::TeardownRuntime
            } else {
                SandboxWorkStep::MarkRetired
            }
        );
        assert_eq!(
            f.custody.revocations(&f.claim.id).await.unwrap().len(),
            usize::from(fail)
        );
        if fail {
            assert!(row.credential.revoke_debt.is_empty());
            assert!(row.purge_after.is_none());
            assert!(!worker
                .run_one(&f.claim.id, SystemTime::now())
                .await
                .unwrap());
            let revision = row.revision;
            row.work.ready_at = at(-1);
            row.revision += 1;
            f.store.save_sandbox(revision, row).await.unwrap();
        }
    }
    assert!(worker
        .run_one(&f.claim.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(
        f.store
            .get_sandbox(&f.claim.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Retired
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn retirement_unknown_settlement_commit_holds_cleanup_until_successor_rechecks() {
    use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, WriteDisposition};
    use layer2_core::OutboxStatus;

    let mut f = Fixture::new("retirement_unknown_gate").await;
    let issuing = f.issue(1);
    f.prepare().await.respond(503, "");
    assert!(matches!(
        issuing.await.unwrap(),
        Ok(Err(CredentialError::Uncertain))
    ));
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-lost-debt-ack",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must preserve the unresolved mint");
    };
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let before = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    let events = f.store.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    assert_eq!(
        f.store
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );

    let app = format!("retirement-gate-{}", uuid::Uuid::new_v4());
    let store = retirement_fixture::settlement_store(&f, &app).await;
    let outbox = store.outbox_debts();
    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [debt] = due.as_slice() else {
        panic!("the exact issuance must be the only payable debt");
    };
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-settlement", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected the original settlement claim");
    };
    retirement_fixture::lose_settlement_acknowledgement(&f, &app).await;
    let evidence = AttemptResult::Settled {
        evidence_id: "a".repeat(64),
    };
    let result = outbox.finish_claim(&claim, evidence.clone(), now_ms).await;
    f.clear_failpoint().await;
    assert!(result.is_err());
    let successor = peer(&f.name).await;
    assert_eq!(
        successor.get_sandbox(&f.claim.id).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        successor.sandbox_events(&f.claim.id, 0, 100).await.unwrap(),
        events
    );
    let inventory = successor.outbox_debts().inventory(&[shard]).await.unwrap();
    assert!(inventory.iter().any(|debt| {
        debt.kind == CompensationDebtKind::CredentialRevoke
            && debt.status == OutboxStatus::Settled
            && debt.count == 1
    }));
    assert_eq!(
        successor
            .outbox_debts()
            .finish_claim(&claim, evidence, now_ms)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    let terminal = successor
        .publish_retirement(&target, now_ms, Duration::ZERO)
        .await
        .unwrap();
    assert!(matches!(terminal, RetirementPublication::Retired { .. }));
    let after = successor.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    assert_eq!(after.len(), events.len() + 1);
    assert!(after.starts_with(&events));
    assert_eq!(
        f.store
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        terminal
    );
    assert_eq!(
        f.store.sandbox_events(&f.claim.id, 0, 100).await.unwrap(),
        after
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_missing_intent_behind_issuance_marker_cannot_clear_obligation() {
    let f = Fixture::new("retirement_missing_intent").await;
    set_issuance_marker(&f, Some(1)).await;
    let peer = peer(&f.name).await;
    let filter = doc! {"_id": f.claim.id.as_str()};
    let original = peer.sandboxes.find_one(filter.clone()).await.unwrap();
    let events = peer.sandbox_events(&f.claim.id, 0, 10).await.unwrap();
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-missing-mint-intent",
        member: "fixture-sealer",
        now_ms,
    };
    assert!(matches!(
        peer.seal_retirement_with_wake(&request, |_, _| {
            panic!("an unverified issuance marker cannot wake retirement");
        })
        .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(peer.sandboxes.find_one(filter).await.unwrap(), original);
    assert_eq!(
        peer.sandbox_events(&f.claim.id, 0, 10).await.unwrap(),
        events
    );
    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    assert!(peer
        .outbox_debts()
        .due_in(&[shard], now_ms, 10)
        .await
        .unwrap()
        .is_empty());
    f.cleanup().await;
}
