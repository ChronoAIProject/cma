use super::legacy_admission_tests::{independent_custody, retained};
use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::{CredentialRevocation, IssuanceIdentity, IssuanceState};
use crate::store::outbox_debts::{CredentialTarget, DebtPayload};

async fn reject_command(f: &Fixture, app: &str, command: &str) -> i32 {
    f.client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":"alwaysOn",
            "data":{"failCommands":[command], "appName":app, "errorCode":2_i32}
        })
        .await
        .unwrap()
        .get_i32("count")
        .unwrap()
}

async fn finish_rejection(f: &Fixture, before: i32) {
    let result = f
        .client
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
        .await
        .unwrap();
    assert!(result.get_i32("count").unwrap() > before);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn rejected_issuance_barrier_cannot_dispatch_an_unowned_key() {
    let mut f = Fixture::new("issuance_barrier_rejected").await;
    let app = format!("barrier-rejected-{}", uuid::Uuid::new_v4());
    f.use_custody_app(&app).await;
    let before = reject_command(&f, &app, "update").await;
    let issuing = f.issue(1);
    acknowledgements::prepare_only(&mut f).await;
    let result = issuing.await.unwrap().unwrap();
    finish_rejection(&f, before).await;
    assert!(matches!(result, Err(CredentialError::Unavailable(_))));
    assert!(f.custody.issuance(&f.claim).await.unwrap().is_none());
    assert!(f.custody.list(&f.claim.id).await.unwrap().is_empty());
    assert_eq!(f.peer.count(), 2, "only preparation reached the provider");

    f.takeover().await;
    let retry = f.issue(1);
    let mint = f.prepare().await;
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let body: Value = serde_json::from_slice(&mint.body).unwrap();
    assert_eq!(
        body["name"],
        format!("cma:work-contract:{}", intent.operation_id)
    );
    assert_eq!(intent.state, IssuanceState::Unknown);
    accepted(mint);
    assert!(retry.await.unwrap().unwrap().is_ok());
    assert_eq!(f.peer.count_route("POST", "/api/v1/api-keys"), 1);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn rejected_result_write_keeps_discoverable_responsibility_after_return() {
    let mut f = Fixture::new("issuance_result_rejected").await;
    let app = format!("result-rejected-{}", uuid::Uuid::new_v4());
    f.use_custody_app(&app).await;
    let issuing = f.issue(1);
    let mint = f.prepare().await;
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    let body: Value = serde_json::from_slice(&mint.body).unwrap();
    assert_eq!(
        body["name"],
        format!("cma:work-contract:{}", intent.operation_id)
    );
    let before = reject_command(&f, &app, "insert").await;
    accepted(mint);
    let result = issuing.await.unwrap().unwrap();
    finish_rejection(&f, before).await;
    assert!(matches!(result, Err(CredentialError::Uncertain)));
    assert_eq!(
        f.custody.issuance(&f.claim).await.unwrap(),
        Some(intent.clone())
    );
    assert!(f.custody.list(&f.claim.id).await.unwrap().is_empty());

    f.takeover().await;
    assert_eq!(
        f.custody.issuance(&f.claim).await.unwrap(),
        Some(intent.clone())
    );
    assert!(matches!(
        f.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    f.due_observation().await;
    let observing = f.issue(1);
    let request = f.peer.next().await;
    assert_eq!(request.method, axum::http::Method::GET);
    assert_eq!(request.uri.path(), "/api/v1/api-keys");
    request.respond(503, "fixture observation unavailable");
    assert!(matches!(
        observing.await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    let unresolved = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    assert_eq!(unresolved.operation_id, intent.operation_id);
    assert_eq!(unresolved.state, IssuanceState::Unknown);
    assert_eq!(unresolved.original_fence, intent.original_fence);

    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &unresolved.identity
    else {
        panic!("the rejected result must retain the original mint authority");
    };
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-rejected-result",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal with the unresolved mint debt");
    };
    let successor = peer(&f.name).await;
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let events = successor.sandbox_events(&f.claim.id, 0, 100).await.unwrap();
    assert_eq!(
        successor
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let blocked = successor.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(blocked.status, SandboxStatus::Retiring);
    assert!(blocked.purge_after.is_none());
    assert_eq!(
        successor.sandbox_events(&f.claim.id, 0, 100).await.unwrap(),
        events
    );
    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let due = successor
        .outbox_debts()
        .due_in(&[shard], now_ms, 10)
        .await
        .unwrap();
    let [debt] = due.as_slice() else {
        panic!("only the original mint debt may be eligible");
    };
    assert_eq!(debt.owner_id, f.claim.owner);
    assert_eq!(debt.origin_fence, Some(receipt.op_fence));
    assert_eq!(
        debt.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Mint {
            mint_op_id: unresolved.operation_id.clone(),
            provider_identity: provider_identity.clone(),
            request_digest: request_digest.clone(),
        }])
    );
    assert_eq!(
        f.custody.issuance(&blocked).await.unwrap(),
        Some(unresolved)
    );
    assert_eq!(f.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(f.peer.count(), 4, "no compensating revoke or new mint");
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn conflicting_retained_result_cannot_replace_the_inflight_key_obligation() {
    let mut f = Fixture::new("issuance_result_conflict").await;
    let issuing = f.issue(1);
    let mint = f.prepare().await;
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    // Model retained custody arriving after dispatch. Current generic writers
    // refuse managed material; this fixture does not authorize an old writer.
    let winner = retained(&f);
    f.custody.seed_retained_for_test(&winner).await;
    accepted(mint);
    assert!(matches!(
        issuing.await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    assert_eq!(
        f.custody.issuance(&f.claim).await.unwrap(),
        Some(intent.clone())
    );

    f.takeover().await;
    assert!(matches!(
        f.issue(1).await.unwrap().unwrap(),
        Err(CredentialError::Uncertain)
    ));
    assert!(matches!(
        f.controller.settle_revocations(&f.claim).await,
        Err(CredentialError::Uncertain)
    ));
    let stored = f.custody.get(&f.claim.id, 1).await.unwrap().unwrap();
    assert_eq!(stored.authority, winner.authority);
    assert_eq!(stored.value.expose(), winner.value.expose());
    assert_eq!(f.custody.issuance(&f.claim).await.unwrap(), Some(intent));
    assert_eq!(
        f.peer.count(),
        3,
        "neither key may be blindly revoked or replaced"
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn retained_loser_debt_survives_revoke_and_delete_failures_across_restart() {
    let mut f = Fixture::new_mode("retained_loser_failures", false).await;
    let winner = retained(&f);
    f.custody.seed_retained_for_test(&winner).await;
    let loser = CredentialRevocation {
        sandbox_id: f.claim.id.clone(),
        owner: f.claim.owner.clone(),
        provider_key_id: "retained-loser-key".into(),
    };
    let unrelated = CredentialRevocation {
        sandbox_id: SandboxId::generate(),
        owner: SubjectId::new("unrelated-owner"),
        provider_key_id: loser.provider_key_id.clone(),
    };
    for debt in [&loser, &unrelated] {
        f.custody.queue_revocation(debt.clone()).await.unwrap();
    }
    let observer = independent_custody(&f).await;
    for attempt in 0..3 {
        let app = format!("loser-recovery-{}", uuid::Uuid::new_v4());
        f.use_custody_app(&app).await;
        let before = if attempt == 1 {
            Some(reject_command(&f, &app, "delete").await)
        } else {
            None
        };
        let controller = f.controller.clone();
        let claim = f.claim.clone();
        let recovering =
            tokio::spawn(async move { controller.issue(&claim, 1, SystemTime::now()).await });
        let request = f.peer.next().await;
        assert_eq!(request.method, axum::http::Method::DELETE);
        assert_eq!(request.uri.path(), "/api/v1/api-keys/retained-loser-key");
        request.respond(if attempt == 0 { 503 } else { 204 }, "");
        let result = recovering.await.unwrap();
        if let Some(before) = before {
            finish_rejection(&f, before).await;
        }
        let debts = observer.revocations(&f.claim.id).await.unwrap();
        if attempt < 2 {
            assert!(matches!(result, Err(CredentialError::Unavailable(_))));
            assert_eq!(debts.as_slice(), std::slice::from_ref(&loser));
        } else {
            let recovered = result.unwrap();
            assert_eq!(recovered.authority, winner.authority);
            assert_eq!(recovered.value.expose(), winner.value.expose());
            assert!(debts.is_empty());
        }
        assert_eq!(
            observer
                .revocations(&unrelated.sandbox_id)
                .await
                .unwrap()
                .as_slice(),
            std::slice::from_ref(&unrelated)
        );
        let stored = observer.get(&f.claim.id, 1).await.unwrap().unwrap();
        assert_eq!(stored.authority, winner.authority);
        assert_eq!(stored.value.expose(), winner.value.expose());
    }
    assert_eq!(
        f.peer
            .count_route("DELETE", "/api/v1/api-keys/retained-loser-key"),
        3
    );
    assert_eq!(f.peer.count(), 3);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_census_cannot_authorize_cleanup_after_claim_takeover() {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, WriteDisposition};
    use cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS;
    use layer2_core::CompensationDebtKind;

    let mut f = Fixture::new("retirement_stale_gate").await;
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
        op_id: "fixture-retirement-claim-takeover",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("the unresolved mint must be sealed as a debt");
    };
    let sealed = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    let shard = layer2_core::sandbox_shard_id(f.claim.id.as_str());
    let outbox = f.store.outbox_debts();
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [candidate] = due.as_slice() else {
        panic!("retirement must account for the original mint");
    };
    assert_eq!(candidate.kind, CompensationDebtKind::CredentialRevoke);
    let ClaimOutcome::Claimed(predecessor) = outbox
        .claim_in(candidate, "fixture-predecessor", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("first replica must claim the debt");
    };
    let rows = f
        .client
        .database(&f.name)
        .collection::<Document>(OUTBOX_DEBTS);
    assert_eq!(
        rows.update_one(
            doc! {"_id": &candidate.debt_key, "claim.member": &predecessor.member},
            doc! {"$set": {"claim.expires_at_ms": now_ms - 1}},
        )
        .await
        .unwrap()
        .modified_count,
        1
    );
    let independent = peer(&f.name).await;
    let replacement = independent.outbox_debts();
    let candidates = replacement.due_in(&[shard], now_ms, 10).await.unwrap();
    let [candidate] = candidates.as_slice() else {
        panic!("the expired claim must expose the same debt");
    };
    let ClaimOutcome::Claimed(successor) = replacement
        .claim_in(candidate, "fixture-successor", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("replacement replica must take over the expired claim");
    };
    assert_eq!(successor.debt_key, predecessor.debt_key);
    assert_eq!(successor.revision, predecessor.revision + 1);
    assert_eq!(
        outbox
            .finish_claim(
                &predecessor,
                AttemptResult::Settled {
                    evidence_id: "fixture-stale-mint-receipt".into(),
                },
                now_ms
            )
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    let target = RetireTarget {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        independent
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        independent.get_sandbox(&f.claim.id).await.unwrap(),
        Some(sealed)
    );
    f.cleanup().await;
}
