use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::IssuanceIdentity;
use crate::store::outbox_debts::{CredentialTarget, DebtPayload};
use layer2_core::sandbox::SandboxPolicy;
use layer2_core::OutboxStatus;
use retirement_fixture::outbox_worker::{
    await_debt, mint_receipt_request, read_debt, RunningOutbox,
};

struct ProviderKey {
    id: String,
    expires_at: SystemTime,
}

impl ProviderKey {
    fn accept_without_result(request: Exchange, now: SystemTime) -> Self {
        assert_eq!(request.method, axum::http::Method::POST);
        assert_eq!(request.uri.path(), "/api/v1/api-keys");
        request.stall_body();
        Self {
            id: format!("provider-{}", uuid::Uuid::new_v4().simple()),
            expires_at: now + Duration::from_secs(30 * 24 * 60 * 60),
        }
    }

    fn assert_live(&self, peer: &Peer, now: SystemTime) {
        assert!(now < self.expires_at);
        assert_eq!(
            peer.count_route("DELETE", &format!("/api/v1/api-keys/{}", self.id)),
            0
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lost_issuance_reply_retains_discoverable_owner_beyond_retention_grace() {
    let mut f = Fixture::new("purge_owner_unknown").await;
    let started = SystemTime::now();
    let issuing = f.issue(1);
    let provider = ProviderKey::accept_without_result(f.prepare().await, started);
    issuing.abort();
    assert!(issuing.await.unwrap_err().is_cancelled());
    let intent = f.custody.issuance(&f.claim).await.unwrap().unwrap();
    assert_eq!(intent.state, crate::sandbox::IssuanceState::Unknown);
    let policy = SandboxPolicy::default();
    assert_eq!(
        policy.retention_grace,
        Duration::from_secs(7 * 24 * 60 * 60)
    );
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &intent.identity
    else {
        panic!("the uncertain mint must retain the exact issuer request");
    };
    let later = started + policy.retention_grace + Duration::from_secs(60);
    let later_ms = i64::try_from(
        later
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &f.claim.id,
        owner: &f.claim.owner,
        op_id: "fixture-retire-unknown-issuer-result",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = f
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("retirement must seal while issuance remains unresolved");
    };
    let blocked = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
    assert_eq!(blocked.status, SandboxStatus::Retiring);
    assert!(blocked.purge_after.is_none());
    let shard = layer2_core::sandbox_shard_id(blocked.id.as_str());
    let outbox = f.store.outbox_debts();
    let due = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
    let [debt] = due.as_slice() else {
        panic!("the seal must retain one original mint debt");
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: intent.operation_id.clone(),
        provider_identity: provider_identity.clone(),
        request_digest: request_digest.clone(),
    };
    assert_eq!(debt.payload, DebtPayload::Credentials(vec![mint.clone()]));
    let key = debt.debt_key.clone();
    let initial = read_debt(&f, &key).await;
    let worker = RunningOutbox::start(&f, &f.store, None);
    let lookup = mint_receipt_request(&mut f.peer, &mint).await;
    let claimed = read_debt(&f, &key).await;
    let claim_revision = claimed.get_i64("claim_revision").unwrap();
    assert_eq!(
        claim_revision,
        initial.get_i64("claim_revision").unwrap_or(0) + 1
    );
    lookup.respond(404, "");
    let retry = await_debt(&f, &key, |row| {
        row.get_str("status").ok() == Some(OutboxStatus::Pending.as_str())
            && row.get_str("last_error").ok() == Some("proof_unavailable")
            && !row.contains_key("claim")
    })
    .await;
    worker.stop().await;
    assert_eq!(retry["payload"], initial["payload"]);
    assert_eq!(retry.get_i64("claim_revision").unwrap(), claim_revision);
    assert_eq!(retry.get_i64("attempts").unwrap(), 1);
    let next_attempt = retry.get_i64("next_attempt_at_ms").unwrap();
    assert!(next_attempt > now_ms);
    assert!(outbox
        .due_in(&[shard], now_ms, 10)
        .await
        .unwrap()
        .is_empty());

    let reopened = peer(&f.name).await;
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        reopened
            .publish_retirement(&target, later_ms, policy.retention_grace)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let held = reopened.get_sandbox(&blocked.id).await.unwrap().unwrap();
    assert_eq!(held, blocked);
    let due = reopened
        .outbox_debts()
        .due_in(&[shard], later_ms, 10)
        .await
        .unwrap();
    let [pending] = due.as_slice() else {
        panic!("a missing issuer receipt must leave a discoverable debt");
    };
    assert_eq!(pending.debt_key, key);
    assert_eq!(pending.owner_id, held.owner);
    assert_eq!(
        pending.claim_revision,
        Some(u64::try_from(claim_revision).unwrap())
    );
    assert_eq!(pending.next_attempt_at_ms, next_attempt);
    assert_eq!(
        pending.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Mint {
            mint_op_id: intent.operation_id.clone(),
            provider_identity: provider_identity.clone(),
            request_digest: request_digest.clone(),
        }])
    );
    let before_events = reopened.sandbox_events(&held.id, 0, 100).await.unwrap();
    let worker = RunningOutbox::start(&f, &reopened, None);
    let lookup = mint_receipt_request(&mut f.peer, &mint).await;
    let successor_claim = read_debt(&f, &key).await;
    assert_eq!(successor_claim["payload"], retry["payload"]);
    assert_eq!(
        successor_claim.get_i64("claim_revision").unwrap(),
        claim_revision + 1
    );
    lookup.respond(404, "");
    let retried = await_debt(&f, &key, |row| {
        row.get_i64("attempts").ok() == Some(2) && !row.contains_key("claim")
    })
    .await;
    worker.stop().await;
    assert_eq!(
        retried.get_str("status").unwrap(),
        OutboxStatus::Pending.as_str()
    );
    assert_eq!(retried.get_str("last_error").unwrap(), "proof_unavailable");
    assert_eq!(retried["payload"], retry["payload"]);
    assert_eq!(
        retried.get_i64("claim_revision").unwrap(),
        claim_revision + 1
    );
    assert!(retried.get_i64("next_attempt_at_ms").unwrap() > next_attempt);
    assert_eq!(
        reopened
            .publish_retirement(&target, later_ms, policy.retention_grace)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        reopened.get_sandbox(&held.id).await.unwrap(),
        Some(held.clone())
    );
    assert_eq!(
        reopened.sandbox_events(&held.id, 0, 100).await.unwrap(),
        before_events
    );
    assert_eq!(f.custody.issuance(&held).await.unwrap(), Some(intent));
    assert!(f.custody.list(&held.id).await.unwrap().is_empty());
    assert_eq!(f.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(
        f.peer.count(),
        5,
        "cleanup only reads the original issuer receipt on each attempt"
    );
    provider.assert_live(&f.peer, later);
    f.cleanup().await;
}
