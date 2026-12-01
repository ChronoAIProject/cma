use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::IssuanceIdentity;
use crate::store::outbox_debts::{CredentialTarget, DebtPayload};
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
use std::sync::atomic::Ordering;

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
    let mut f = Fixture::new("retirement_receipt").await;
    let issuing = f.issue(1);
    f.prepare().await.respond(503, "");
    assert!(matches!(
        issuing.await.unwrap(),
        Ok(Err(CredentialError::Uncertain))
    ));
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let crate::sandbox::IssuanceIdentity::Prepared { request_digest, .. } = &intent.identity else {
        panic!("retirement receipt requires an exact mint identity");
    };
    let (worker, _) = retirement_fixture::begin(&f).await;
    assert!(worker
        .run_one(&f.claim.id, SystemTime::now())
        .await
        .unwrap());
    assert!(worker
        .run_one(&f.claim.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(f.peer.count(), 3, "the switch defaults off");

    f.controller =
        ManagedSandboxCredentials::new(f.issuer.clone(), Arc::new(Tokens), f.custody.clone())
            .with_retirement_receipts(true);
    // Use the same Mongo client for lifecycle publication and custody, as
    // production does when both stores share a transaction.
    let (worker, _) = retirement_fixture::begin_with_store(&f, Arc::new(f.store.clone())).await;
    let before = f.store.owner_capacity(&f.claim.owner).await.unwrap();
    assert_eq!(before.counts, vec![(SandboxStatus::Retiring, 1)]);
    for (owner, marker_change) in [
        ("wrong-fixture-owner", None),
        (f.claim.owner.as_str(), Some(None)),
        (f.claim.owner.as_str(), Some(Some(0))),
        (f.claim.owner.as_str(), None),
    ] {
        let mut blocked = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
        assert_eq!(
            blocked.work.step,
            SandboxWorkStep::RevokeRetirementCredentials
        );
        let revision = blocked.revision;
        blocked.work.ready_at = at(-1);
        blocked.work.attempts = 0;
        blocked.revision += 1;
        f.store.save_sandbox(revision, blocked).await.unwrap();
        let worker = worker.clone();
        let id = f.claim.id.clone();
        let running = tokio::spawn(async move { worker.run_one(&id, SystemTime::now()).await });
        let request = f.peer.next().await;
        assert_eq!(request.method, axum::http::Method::GET);
        assert_eq!(
            request.uri.path(),
            format!(
                "/api/v1/api-key-issuances/{}/retirement",
                intent.operation_id
            )
        );
        assert_eq!(
            request.uri.query(),
            Some(format!("request_sha256={request_digest}").as_str())
        );
        if let Some(marker) = marker_change {
            // The parent can lose its marker after the read preflight.
            // Receipt publication still has to refuse the transaction.
            set_issuance_marker(&f, marker).await;
        }
        request.json(json!({
            "operation_id": intent.operation_id, "owner": owner, "request_sha256": request_digest,
            "receipt_id": "provider-retirement-receipt", "revision": 1,
            "state": "revoked", "key_id": "fixture-key-id"
        }));
        assert!(running.await.unwrap().unwrap());
        if marker_change.is_some() {
            let current = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
            assert_eq!(
                current.work.step,
                SandboxWorkStep::RevokeRetirementCredentials
            );
            let parent = Kind::Sandbox
                .rows(&f.store)
                .find_one(doc! {"_id":f.claim.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                parent.get("credential_issuance_fence"),
                marker_change.flatten().map(Bson::Int64).as_ref()
            );
            set_issuance_marker(&f, Some(1)).await;
            assert!(!f
                .custody
                .has_retirement_receipt(&current, &intent)
                .await
                .unwrap());
        }
    }
    let advanced = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(advanced.work.step, SandboxWorkStep::TeardownRuntime);
    assert_eq!(
        f.custody.issuance(&advanced).await.unwrap().as_ref(),
        Some(&intent)
    );
    assert!(f.custody.list(&advanced.id).await.unwrap().is_empty());
    for invalid in [None, Some(0)] {
        set_issuance_marker(&f, invalid).await;
        assert!(matches!(
            f.controller.settle_revocations(&advanced).await,
            Err(CredentialError::Security(_))
        ));
    }
    set_issuance_marker(&f, Some(2)).await;
    // A new controller with the switch off can finish already accepted work.
    f.controller =
        ManagedSandboxCredentials::new(f.issuer.clone(), Arc::new(Tokens), f.custody.clone());
    retirement_fixture::retire(&f).await;
    let quota = f.store.owner_capacity(&f.claim.owner).await.unwrap();
    assert!(quota.counts.is_empty());
    assert_eq!(
        f.peer.count(),
        7,
        "recovery never replays the mint or needs a second receipt"
    );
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_census_cannot_authorize_cleanup_after_claim_takeover() {
    let f = Fixture::new("retirement_stale_gate").await;
    let (worker, scans) = retirement_fixture::begin(&f).await;
    start_teardown(&f).await;
    scans.hold_at.store(2, Ordering::SeqCst);
    let id = f.claim.id.clone();
    let running = tokio::spawn(async move { worker.run_one(&id, SystemTime::now()).await });
    scans.entered.notified().await;
    let independent = peer(&f.name).await;
    Kind::Sandbox
        .set(
            &independent,
            doc! {"work_lease_expires_at":at(-1),"record.work.lease.expires_at":at(-1)},
        )
        .await;
    let successor = independent
        .claim_sandbox_work(&f.claim.id, "successor", at(0), at(15))
        .await
        .unwrap()
        .unwrap();
    scans.resume.notify_one();
    assert!(running.await.unwrap().is_err());
    assert_eq!(
        independent.get_sandbox(&f.claim.id).await.unwrap().unwrap(),
        successor
    );
    assert_eq!(successor.work.step, SandboxWorkStep::TeardownRuntime);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn retirement_unknown_settlement_commit_holds_cleanup_until_successor_rechecks() {
    let f = Fixture::new("retirement_unknown_gate").await;
    let app = format!("retirement-gate-{}", uuid::Uuid::new_v4());
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let store = Arc::new(
        MongoSandboxStore::open(&client, &f.name)
            .await
            .unwrap()
            .with_renewable_work(true),
    );
    let (worker, scans) = retirement_fixture::begin_with_store(&f, store).await;
    start_teardown(&f).await;
    scans.hold_at.store(2, Ordering::SeqCst);
    let id = f.claim.id.clone();
    let runner = worker.clone();
    let running = tokio::spawn(async move { runner.run_one(&id, SystemTime::now()).await });
    scans.entered.notified().await;
    let before = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    let events = f.store.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    f.commit_failpoint(&app, 100).await;
    scans.resume.notify_one();
    let result = running.await.unwrap();
    f.clear_failpoint().await;
    assert!(result.is_err());
    let after = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(
        after.revision,
        before.revision + 1,
        "settlement committed despite lost ACK"
    );
    assert_eq!(after.work.step, SandboxWorkStep::TeardownRuntime);
    assert_eq!(after.status, SandboxStatus::Retiring);
    assert_eq!(
        f.store.sandbox_events(&f.claim.id, 0, 100).await.unwrap(),
        events
    );
    Kind::Sandbox
        .set(
            &f.store,
            doc! {"work_lease_expires_at":at(-1),"record.work.lease.expires_at":at(-1)},
        )
        .await;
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
            .work
            .step,
        SandboxWorkStep::MarkRetired
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_missing_intent_behind_issuance_marker_cannot_clear_obligation() {
    let f = Fixture::new("retirement_missing_intent").await;
    let (worker, _) = retirement_fixture::begin(&f).await;
    Kind::Sandbox
        .set(&f.store, doc! {"credential_issuance_fence":1_i64})
        .await;
    for _ in 0..2 {
        assert!(worker
            .run_one(&f.claim.id, SystemTime::now())
            .await
            .unwrap());
    }
    let row = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(row.status, SandboxStatus::Retiring);
    assert_eq!(row.work.step, SandboxWorkStep::RevokeRetirementCredentials);
    assert!(row.purge_after.is_none());
    f.cleanup().await;
}
