use super::{RetireRequest, RetirementOutcome, SandboxStore};
use crate::auth::{keys::KeyIssuer, persistence::SecretValue};
use crate::dependency_test_support::{finish, Peer};
use crate::outbox::credential::CredentialRetirement;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::sandbox::OwnerTokenSource;
use crate::store::outbox_debts::{
    AttemptResult, ClaimOutcome, CredentialTarget, DebtCandidate, DebtPayload, WriteDisposition,
};
use crate::store::MongoSandboxStore;
use layer2_core::{sandbox_shard_id, OutboxStatus, SubjectId};
use mongodb::bson::{doc, Document};
use serde_json::json;
use std::{sync::Arc, time::Duration};

struct Grant(SubjectId);

#[async_trait::async_trait]
impl OwnerTokenSource for Grant {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner, &self.0);
        Ok(Some(SecretValue::new("synthetic-owner-grant".into())))
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn numbered_retirement_settles_an_unknown_mint_only_under_current_outbox_custody() {
    const MINT: &str = "fixture-b5-original-mint";
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut parent = super::super::Fixture::new().await.harness.create().await;
    parent.credential.current = None;
    parent.credential.delivered = false;
    assert!(parent.lifecycle.home.is_none());
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut provider = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &provider.origin,
        "fixture",
    ));
    let provider_identity = issuer.provider_identity();
    let digest = "b".repeat(64);
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": parent.id.as_str(), "record": {
                "operation_id": MINT, "sandbox_id": parent.id.as_str(),
                "owner": parent.owner.as_str(), "generation": 1_i64,
                "identity": { "kind": "prepared", "provider_identity": &provider_identity,
                              "request_digest": &digest },
                "original_holder": "fixture-creator", "original_fence": 1_i64,
                "created_at": &parent.created_at, "next_check_at": &parent.created_at,
                "state": "unknown",
            },
        })
        .await
        .unwrap();

    let phases = store.sandbox_phases("retiring");
    let now = phases.server_time_ms().await.unwrap();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-b5-numbered-retirement",
        member: "fixture-retirer",
        now_ms: now,
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("the unresolved mint belongs in the numbered retirement seal");
    };
    let retiring = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert!(retiring.work.lease.is_none());
    let lease = retiring.in_flight_operation().unwrap();
    assert_eq!(lease.op_id, receipt.op_id);
    assert_eq!(lease.op_fence, receipt.op_fence);
    assert_eq!(provider.count(), 0);

    let writer = store.outbox_debts();
    let buckets = [sandbox_shard_id(parent.id.as_str())];
    let [debt]: [DebtCandidate; 1] = writer
        .due_in(&buckets, now, 2)
        .await
        .unwrap()
        .try_into()
        .unwrap();
    let mint = CredentialTarget::Mint {
        mint_op_id: MINT.into(),
        provider_identity,
        request_digest: digest.clone(),
    };
    assert_eq!(debt.payload, DebtPayload::Credentials(vec![mint.clone()]));
    let ClaimOutcome::Claimed(first) = writer
        .claim_in(&debt, "fixture-old-outbox-worker", now, now + 3_000)
        .await
        .unwrap()
    else {
        panic!("the first worker must acquire the original mint debt");
    };
    let result = lookup_mint(&mut provider, &issuer, &parent.owner, &mint).await;

    let current_time = phases.server_time_ms().await.unwrap();
    let wait = u64::try_from(first.expires_at_ms.saturating_sub(current_time).max(0)).unwrap();
    tokio::time::sleep(Duration::from_millis(wait + 25)).await;
    let now = phases.server_time_ms().await.unwrap();
    let [same]: [DebtCandidate; 1] = writer
        .due_in(&buckets, now, 2)
        .await
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(same.debt_key, debt.debt_key);
    assert_eq!(same.payload, debt.payload);
    let ClaimOutcome::Claimed(current) = writer
        .claim_in(&same, "fixture-current-outbox-worker", now, now + 30_000)
        .await
        .unwrap()
    else {
        panic!("the expired outbox worker must lose custody of the same debt");
    };
    assert!(current.revision > first.revision);
    // Use the old completion's time so the durable filter itself must reject it.
    assert_eq!(
        writer
            .finish_claim(&first, result.clone(), request.now_ms)
            .await
            .unwrap(),
        WriteDisposition::Superseded,
    );
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        store
            .publish_retirement(&target, now, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let replayed = lookup_mint(&mut provider, &issuer, &parent.owner, &mint).await;
    assert_eq!(replayed, result);
    assert_eq!(provider.count(), 2);
    assert_eq!(
        writer.finish_claim(&current, replayed, now).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled),
    );
    assert!(matches!(
        store
            .publish_retirement(&target, now, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    database.drop().await.unwrap();
}

async fn lookup_mint(
    peer: &mut Peer,
    issuer: &Arc<KeyIssuer>,
    owner: &SubjectId,
    mint: &CredentialTarget,
) -> AttemptResult {
    let CredentialTarget::Mint {
        mint_op_id,
        request_digest,
        ..
    } = mint
    else {
        panic!("expected the original mint");
    };
    let issuer = issuer.clone();
    let subject = owner.clone();
    let target = mint.clone();
    let dispatched = tokio::spawn(async move {
        CredentialRetirement {
            issuer: &issuer,
            grants: &Grant(subject.clone()),
            exact_keys: None,
        }
        .retire_credential(&subject, &target, None, &|| true)
        .await
    });
    let lookup = peer.next().await;
    assert_eq!(lookup.method, axum::http::Method::GET);
    assert_eq!(
        lookup.uri.path(),
        format!("/api/v1/api-key-issuances/{mint_op_id}/retirement")
    );
    assert_eq!(
        lookup.uri.query(),
        Some(format!("request_sha256={request_digest}").as_str())
    );
    lookup.json(json!({
        "operation_id": mint_op_id, "owner": owner.as_str(), "request_sha256": request_digest,
        "state": "no_issuance", "receipt_id": "original-mint-proof", "revision": 1,
    }));
    let evidence_id = finish(dispatched).await.unwrap();
    assert_eq!(evidence_id.len(), 64);
    AttemptResult::Settled { evidence_id }
}
