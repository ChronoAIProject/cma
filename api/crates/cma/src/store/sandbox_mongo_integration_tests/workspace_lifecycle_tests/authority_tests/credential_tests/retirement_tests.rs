use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::IssuanceIdentity;
use crate::store::outbox_debts::{CredentialTarget, DebtPayload};
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};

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
            let owner_grant = mint.headers[axum::http::header::AUTHORIZATION].clone();
            accepted(mint);
            let revoke = f.peer.next().await;
            late_mint_cleanup::assert_revoke(&revoke, &owner_grant);
            revoke.respond(204, "");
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

mod receipt_authority;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_receipt_releases_quota_and_survives_worker_replacement() {
    // A foreign issuer owner is terminally rejected by the canonical worker;
    // use a separate admitted Sandbox for the successful replacement path.
    use receipt_authority::ReceiptCase;
    for case in [
        ReceiptCase::ForeignOwner,
        ReceiptCase::MissingGuard,
        ReceiptCase::ChangedGuard,
        ReceiptCase::Exact,
    ] {
        receipt_authority::assert_retirement_receipt(case).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_census_cannot_authorize_cleanup_after_claim_takeover() {
    retirement_fixture::assert_takeover_fences_terminal_publication().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn retirement_unknown_settlement_commit_holds_cleanup_until_successor_rechecks() {
    use cma_am_auth::auth::keys::CredentialRetirementReceipt;
    use layer2_core::OutboxStatus;
    use retirement_fixture::outbox_worker::{
        await_debt, mint_receipt_request, read_debt, RunningOutbox,
    };
    use sha2::{Digest, Sha256};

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
    let DebtPayload::Credentials(targets) = &debt.payload else {
        panic!("expected credential debt")
    };
    let [mint @ CredentialTarget::Mint {
        mint_op_id,
        request_digest,
        provider_identity,
    }] = targets.as_slice()
    else {
        panic!("expected exact unresolved mint")
    };
    let original = read_debt(&f, &debt.debt_key).await;
    let running = RunningOutbox::start(&f, &store, None);
    let held = mint_receipt_request(&mut f.peer, mint).await;
    let claimed = read_debt(&f, &debt.debt_key).await;
    let claim_revision = claimed.get_i64("claim_revision").unwrap();
    assert_eq!(
        claim_revision,
        original.get_i64("claim_revision").unwrap_or(0) + 1
    );
    assert!(claimed.contains_key("claim"));
    let count = retirement_fixture::lose_settlement_acknowledgement(&f, &app).await;
    let reply = json!({
        "operation_id": mint_op_id, "owner": f.claim.owner.as_str(),
        "request_sha256": request_digest, "receipt_id": "fixture-lost-ack-no-issuance",
        "revision": 7, "state": "no_issuance",
    });
    let receipt: CredentialRetirementReceipt = serde_json::from_value(reply.clone()).unwrap();
    assert!(receipt.matches(mint_op_id, &f.claim.owner, request_digest));
    let provider_evidence = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(provider_identity, receipt)).unwrap())
    );
    let expected_evidence =
        layer3_adapter::provider_request_digest(&vec![provider_evidence]).unwrap();
    held.json(reply);
    f.client.database("admin").run_command(doc! {"waitForFailPoint": "failCommand", "timesEntered": count + 1, "maxTimeMS": 10_000_i64}).await.unwrap();
    let settled = await_debt(&f, &debt.debt_key, |row| {
        row.get_str("status").ok() == Some(OutboxStatus::Settled.as_str())
    })
    .await;
    running.stop().await;
    f.clear_failpoint().await;
    let successor = peer(&f.name).await;
    let stored = successor
        .client
        .database(&f.name)
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find_one(doc! {"_id": &debt.debt_key})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, settled);
    assert_eq!(stored["payload"], original["payload"]);
    assert_eq!(stored.get_i64("claim_revision").unwrap(), claim_revision);
    assert_eq!(
        stored.get_i64("attempts").unwrap(),
        original.get_i64("attempts").unwrap() + 1
    );
    assert_eq!(
        stored
            .get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        expected_evidence
    );
    assert!(!stored.contains_key("claim"));
    assert_eq!(
        successor.get_sandbox(&f.claim.id).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        successor.sandbox_events(&f.claim.id, 0, 100).await.unwrap(),
        events
    );
    assert!(successor
        .outbox_debts()
        .due_in(
            &[shard],
            mongodb::bson::DateTime::now().timestamp_millis(),
            10
        )
        .await
        .unwrap()
        .is_empty());
    let terminal = successor
        .publish_retirement(&target, now_ms, Duration::ZERO)
        .await
        .unwrap();
    assert!(matches!(terminal, RetirementPublication::Retired { .. }));
    let after = successor.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    assert_eq!(after.len(), events.len() + 1);
    assert!(after.starts_with(&events));
    let event = after.last().unwrap();
    assert_eq!(event.sandbox_id, f.claim.id);
    assert_eq!(
        event.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Retiring,
            to: SandboxStatus::Retired,
        }
    );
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_settles_independent_queued_debt_before_teardown() {
    retirement_fixture::assert_independent_queued_debt_holds_retirement().await;
}
