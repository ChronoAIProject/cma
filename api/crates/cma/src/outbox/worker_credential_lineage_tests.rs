use super::*;
use crate::{
    auth::persistence::SecretValue,
    dependency_test_support::Peer,
    store::outbox_debts::{
        CredentialTarget, SealedCredentialAuthority, SealedCredentialIssuance,
        SealedCredentialTargetAuthority, CREDENTIAL_ISSUANCE_AUTHORITY,
    },
};
use axum::http::Method;
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{
    sandbox::RetirementAuthorityVersion, sandbox_shard_id, CompensationDebtKind,
    DeterministicKeyTree, SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Client,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Grants(AtomicUsize);

#[async_trait::async_trait]
impl OwnerTokenSource for Grants {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Some(SecretValue::new("fixture-owner-grant".into())))
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn malformed_credential_lineage_is_isolated_before_grant_or_provider_io() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let db = client.database(&format!("outbox_{}", uuid::Uuid::new_v4().simple()));
    let rows = db.collection::<Document>(OUTBOX_DEBTS);
    let store = OutboxDebtStore::new(&db);
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let grants = Arc::new(Grants::default());
    let effects = CredentialEffects {
        issuer: issuer.clone(),
        grants: grants.clone(),
        exact_keys: None,
        settlement: CredentialSettlement::DirectRevocation,
        reauthorization_recovery: true,
    };
    let sandbox = "fixture-lineage";
    let kind = CompensationDebtKind::CredentialRevoke;
    let shard = sandbox_shard_id(sandbox);
    let due = now_ms() - 2_000;
    let mut keys = Vec::new();
    for (fence, key_id) in [
        (1_i64, "fixture-malformed-key"),
        (2, "fixture-reauthorization-changed-after-discovery"),
        (3, "fixture-document-reauthorization"),
        (4, "fixture-healthy-key"),
    ] {
        let op = format!("fixture-retire-{fence}");
        let key = DeterministicKeyTree::new(sandbox, &op, fence as u64).compensation_debt_key(kind);
        let target = CredentialTarget::Key {
            provider_identity: issuer.provider_identity(),
            provider_key_id: key_id.into(),
        };
        let mut row = doc! {
            "_id": &key, "debt_key": &key, "kind": kind.as_str(), "status": "pending",
            "resource_kind": "sandbox", "resource_id": sandbox, "sandbox_id": sandbox,
            "owner_id": "fixture-owner", "shard_id": i32::from(shard),
            "op_id": op, "op_fence": fence, "attempts": 0_i64,
            "created_at_ms": due, "next_attempt_at_ms": due + fence,
            "payload": {"targets": [mongodb::bson::serialize_to_document(&target).unwrap()]},
        };
        if fence == 1 {
            row.insert(CREDENTIAL_ISSUANCE_AUTHORITY, "malformed");
        }
        if matches!(fence, 2 | 3) {
            let authority = SealedCredentialAuthority {
                owner_id: SubjectId::new("fixture-owner"),
                sandbox_id: SandboxId(sandbox.into()),
                targets: vec![SealedCredentialTargetAuthority {
                    target,
                    issuance: Some(SealedCredentialIssuance {
                        mint_op_id: "a".repeat(64),
                        request_digest: "b".repeat(64),
                        generation: 1,
                    }),
                    connection_ref: None,
                    original_grant: Some(RetirementAuthorityVersion {
                        grant: [1; 16],
                        scope: [2; 32],
                        granted_at_ms: 1,
                        token_generation: None,
                    }),
                }],
            };
            row.insert(
                CREDENTIAL_ISSUANCE_AUTHORITY,
                mongodb::bson::serialize_to_document(&authority).unwrap(),
            );
            if fence == 2 {
                row.insert("last_error", "reauthorization_required");
            } else {
                row.insert(
                    "last_error",
                    doc! {"unavailable": mongodb::bson::Bson::Null},
                );
            }
        }
        rows.insert_one(row).await.unwrap();
        keys.push(key);
    }

    let parked = store.due_in(&[shard], now_ms(), CLAIM_LIMIT).await.unwrap();
    assert_eq!(parked[1].debt_key, keys[1]);
    assert!(parked[1].reauthorization_parked);
    assert!(parked[1].sealed_grant.is_some());
    assert!(matches!(parked[1].payload, DebtPayload::Credentials(_)));
    let unknown = rows
        .update_one(
            doc! {"_id": &keys[1]},
            doc! {"$set": {"last_error": "unknown_status"}},
        )
        .await
        .unwrap();
    assert_eq!(unknown.modified_count, 1);
    let due_with_unknown_error = store.due_in(&[shard], now_ms(), CLAIM_LIMIT).await.unwrap();
    assert!(matches!(
        due_with_unknown_error[1].payload,
        DebtPayload::Invalid(AttemptError::InvalidEnvelope)
    ));
    let changed = rows
        .update_one(doc! {"_id": &keys[1]}, doc! {"$set": {"last_error": 7_i64}})
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    let due_with_numeric_error = store.due_in(&[shard], now_ms(), CLAIM_LIMIT).await.unwrap();
    assert!(matches!(
        due_with_numeric_error[1].payload,
        DebtPayload::Invalid(AttemptError::InvalidEnvelope)
    ));
    rows.update_one(
        doc! {"_id": &keys[1]},
        doc! {"$set": {"last_error": "reauthorization_required"}},
    )
    .await
    .unwrap();
    let candidates = store.due_in(&[shard], now_ms(), CLAIM_LIMIT).await.unwrap();
    assert_eq!(
        candidates.len(),
        4,
        "malformed rows must not abort discovery"
    );
    assert_eq!(candidates[1].debt_key, keys[1]);
    assert!(candidates[1].reauthorization_parked);
    assert!(matches!(candidates[1].payload, DebtPayload::Credentials(_)));
    assert_eq!(candidates[2].debt_key, keys[2]);
    assert!(matches!(
        candidates[2].payload,
        DebtPayload::Invalid(AttemptError::InvalidEnvelope)
    ));
    let corrupted_after_discovery = rows
        .update_one(
            doc! {"_id": &keys[1]},
            doc! {"$set": {"last_error": {"unavailable": mongodb::bson::Bson::Null}}},
        )
        .await
        .unwrap();
    assert_eq!(corrupted_after_discovery.modified_count, 1);
    let task = tokio::spawn(async move {
        let mut outcomes = Vec::new();
        for row in candidates {
            outcomes.push(
                attempt(
                    &store,
                    &row,
                    "fixture-member",
                    &|| true,
                    |_| async {
                        let DebtPayload::Credentials(targets) = &row.payload else {
                            panic!("an invalid envelope must not reach dispatch");
                        };
                        credential::deliver(Some(&effects), &store, &row, targets, &|| true)
                            .await
                            .map_err(credential_effect_failure)
                    },
                    now_ms,
                )
                .await
                .unwrap(),
            );
        }
        outcomes
    });

    let delete = peer.next().await;
    assert_eq!(delete.method, Method::DELETE);
    assert_eq!(delete.uri.path(), "/api/v1/api-keys/fixture-healthy-key");
    delete.respond(204, "");
    let list = peer.next().await;
    assert_eq!(list.method, Method::GET);
    assert_eq!(list.uri.path(), "/api/v1/api-keys");
    list.json(serde_json::json!({"keys": []}));
    let outcomes = task.await.unwrap();
    assert_eq!(outcomes[0], None);
    assert_eq!(outcomes[1], None);
    assert_eq!(outcomes[2], None);
    assert!(outcomes[3].is_some());
    assert_eq!(grants.0.load(Ordering::SeqCst), 1);
    assert_eq!(peer.count(), 2);

    let malformed = rows
        .find_one(doc! {"_id": &keys[0]})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        malformed.get_str("status").unwrap(),
        OutboxStatus::DeadLetter.as_str()
    );
    assert_eq!(malformed.get_str("last_error").unwrap(), "invalid_envelope");
    for malformed_state_key in &keys[1..3] {
        let corrupt_park = rows
            .find_one(doc! {"_id": malformed_state_key})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            corrupt_park.get_str("status").unwrap(),
            OutboxStatus::DeadLetter.as_str()
        );
        assert_eq!(
            corrupt_park.get_str("last_error").unwrap(),
            "invalid_envelope"
        );
    }
    let healthy = rows
        .find_one(doc! {"_id": &keys[3]})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        healthy.get_str("status").unwrap(),
        OutboxStatus::Settled.as_str()
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn malformed_credential_error_after_claim_cannot_settle() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let db = client.database(&format!("outbox_{}", uuid::Uuid::new_v4().simple()));
    let rows = db.collection::<Document>(OUTBOX_DEBTS);
    let store = OutboxDebtStore::new(&db);
    let sandbox = "fixture-settlement";
    let op = "fixture-retire";
    let kind = CompensationDebtKind::CredentialRevoke;
    let key = DeterministicKeyTree::new(sandbox, op, 1).compensation_debt_key(kind);
    let shard = sandbox_shard_id(sandbox);
    let now = now_ms();
    let id = doc! {"_id": &key};
    let target = CredentialTarget::Key {
        provider_identity: "fixture-provider".into(),
        provider_key_id: "fixture-key".into(),
    };
    rows.insert_one(doc! {
        "_id": &key, "debt_key": &key, "kind": kind.as_str(), "status": "pending",
        "resource_kind": "sandbox", "resource_id": sandbox, "sandbox_id": sandbox,
        "owner_id": "fixture-owner", "shard_id": i32::from(shard),
        "op_id": op, "op_fence": 1_i64, "attempts": 0_i64,
        "created_at_ms": now - 2_000, "next_attempt_at_ms": now - 1_000,
        "last_error": "unavailable",
        "payload": {"targets": [mongodb::bson::serialize_to_document(&target).unwrap()]},
    })
    .await
    .unwrap();
    let candidates = store.due_in(&[shard], now, 1).await.unwrap();
    assert!(matches!(candidates[0].payload, DebtPayload::Credentials(_)));
    let ClaimOutcome::Claimed(claim) = store
        .claim_in(&candidates[0], "fixture-member", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the valid credential row must be claimed");
    };
    let settled = AttemptResult::Settled {
        evidence_id: "fixture-revocation-receipt".into(),
    };
    for invalid in [
        mongodb::bson::Bson::Int64(7),
        mongodb::bson::Bson::String("unknown_status".into()),
    ] {
        let changed = rows
            .update_one(id.clone(), doc! {"$set": {"last_error": invalid}})
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
        let corrupt = rows.find_one(id.clone()).await.unwrap().unwrap();
        assert!(matches!(
            store.finish_claim(&claim, settled.clone(), now_ms()).await,
            Err(WriterError::Invalid(
                "claimed credential debt changed before settlement"
            ))
        ));
        assert_eq!(rows.find_one(id.clone()).await.unwrap().unwrap(), corrupt);
    }

    let repaired = rows
        .update_one(id.clone(), doc! {"$set": {"last_error": "unavailable"}})
        .await
        .unwrap();
    assert_eq!(repaired.modified_count, 1);
    assert_eq!(
        store.finish_claim(&claim, settled, now_ms()).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let row = rows.find_one(id).await.unwrap().unwrap();
    assert_eq!(
        row.get_str("status").unwrap(),
        OutboxStatus::Settled.as_str()
    );
    assert!(!row.contains_key("last_error"));
    db.drop().await.unwrap();
}
