use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::IssuanceIdentity;
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, CredentialTarget, DebtPayload, WriteDisposition,
};
use layer2_core::sandbox::SandboxPolicy;
use layer2_core::OutboxStatus;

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
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-first-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("worker must claim the original mint debt");
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Retry {
                    next_attempt_at_ms: now_ms + 60_000,
                    error: AttemptError::ProofUnavailable,
                },
                now_ms,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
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
    assert_eq!(pending.debt_key, claim.debt_key);
    assert_eq!(pending.owner_id, held.owner);
    assert_eq!(pending.claim_revision, Some(claim.revision));
    assert_eq!(pending.next_attempt_at_ms, now_ms + 60_000);
    assert_eq!(
        pending.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Mint {
            mint_op_id: intent.operation_id.clone(),
            provider_identity: provider_identity.clone(),
            request_digest: request_digest.clone(),
        }])
    );
    assert_eq!(f.custody.issuance(&held).await.unwrap(), Some(intent));
    assert!(f.custody.list(&held.id).await.unwrap().is_empty());
    assert_eq!(f.peer.count_route("POST", "/api/v1/api-keys"), 1);
    assert_eq!(
        f.peer.count(),
        3,
        "cleanup cannot send provider effects for an unknown key"
    );
    provider.assert_live(&f.peer, later);
    f.cleanup().await;
}
