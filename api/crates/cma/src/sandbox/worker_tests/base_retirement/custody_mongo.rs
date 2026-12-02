use super::*;

use crate::outbox::credential::{CredentialRetirement, CredentialSettlement};
use crate::sandbox::{CredentialRevocation, SandboxCredentialCustody};
use crate::store::outbox_debts::{AttemptResult, ClaimToken, WriterError};
use crate::store::MongoSandboxCredentialStore;
use mongodb::bson::Bson;

pub(super) async fn seed_key_material(database: &Database, sandbox: &Sandbox) {
    let custody =
        MongoSandboxCredentialStore::open_maintenance_fixture(database.client(), database.name())
            .await;
    custody
        .seed_managed_material_fixture(&CredentialMaterial {
            source: sandbox.credential.source.clone(),
            github_route: None,
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            authority: sandbox.credential.current.clone().unwrap(),
            value: SecretValue::new("synthetic-retirement-material".into()),
        })
        .await;
    custody
        .queue_revocation(CredentialRevocation {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            provider_key_id: sandbox
                .credential
                .current
                .as_ref()
                .unwrap()
                .provider_key_id
                .clone(),
        })
        .await
        .unwrap();
}

async fn settle_at_provider(
    fixture: &mut Fixture,
    debt: &DebtCandidate,
    expected_key: &'static str,
) -> AttemptResult {
    let DebtPayload::Credentials(targets) = &debt.payload else {
        panic!("expected numbered credential targets");
    };
    let owner = &fixture.parent.owner;
    let grants = Grant(owner.clone());
    let provider = Provider(fixture.provider.0.clone(), expected_key);
    let service = CredentialRetirement {
        issuer: fixture.provider.0.as_ref(),
        grants: &grants,
        exact_keys: Some(&provider),
        settlement: CredentialSettlement::Receipts,
    };
    let send = async {
        let mut receipts = Vec::new();
        for target in targets {
            let id = layer3_adapter::provider_request_digest(target).unwrap();
            let effect = debt.effect_key("revoke", &id);
            receipts.push(
                service
                    .retire_credential(owner, target, effect.as_ref(), &|| true)
                    .await
                    .unwrap(),
            );
        }
        AttemptResult::Settled {
            evidence_id: layer3_adapter::provider_request_digest(&receipts).unwrap(),
        }
    };
    let replies = async {
        for target in targets {
            let request = fixture.peer.next().await;
            match target {
                CredentialTarget::Mint {
                    mint_op_id,
                    request_digest,
                    ..
                } => {
                    assert_eq!(request.method, axum::http::Method::GET);
                    assert_eq!(
                        request.uri.path(),
                        format!("/api/v1/api-key-issuances/{mint_op_id}/retirement")
                    );
                    request.json(json!({
                        "operation_id": mint_op_id, "owner": owner.as_str(),
                        "request_sha256": request_digest, "receipt_id": "fixture-mint-revoked",
                        "revision": 1, "state": "revoked", "key_id": expected_key,
                    }));
                }
                CredentialTarget::Key {
                    provider_key_id, ..
                } => {
                    assert_eq!(request.method, axum::http::Method::DELETE);
                    assert_eq!(
                        request.uri.path(),
                        format!("/api/v1/api-keys/{provider_key_id}")
                    );
                    assert_eq!(
                        request.headers[axum::http::header::AUTHORIZATION],
                        "Bearer synthetic-owner-grant"
                    );
                    request.respond(204, "");
                }
            }
        }
    };
    let (evidence, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(send, replies)
    })
    .await
    .expect("provider requests and replies must complete");
    evidence
}

async fn claim(fixture: &Fixture, debt: &DebtCandidate) -> ClaimToken {
    let now = DateTime::now().timestamp_millis();
    let ClaimOutcome::Claimed(claim) = fixture
        .store
        .outbox_debts()
        .claim_in(debt, "fixture-credential-custody", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("credential debt must be claimable");
    };
    claim
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_keeps_revoke_debt_until_custody_is_deleted() {
    let mut fixture = Fixture::open_with_key_material(true).await;
    let id = &fixture.parent.id;
    let custody = fixture
        .database
        .collection::<Document>("sandbox_credentials");
    let custody_filter = doc! {"sandbox_id": id.as_str(), "provider_key_id": KEY};
    let revocations = fixture
        .database
        .collection::<Document>("sandbox_credential_revocations");
    let original_revocation = revocations
        .find_one(custody_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let original_material = custody
        .find_one(custody_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let issuance = fixture
        .database
        .collection::<Document>("sandbox_credential_issuance");
    let audit_filter = doc! {"_id": id.as_str()};
    let original_issuance = issuance
        .find_one(audit_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let due = fixture.due(DateTime::now().timestamp_millis()).await;
    let [debt] = due.as_slice() else {
        panic!("expected one original credential debt")
    };
    let claim = claim(&fixture, debt).await;
    let rows = fixture.database.collection::<Document>("outbox_debts");
    let row_filter = doc! {"_id": &debt.debt_key};
    let before = rows.find_one(row_filter.clone()).await.unwrap().unwrap();
    let evidence = settle_at_provider(&mut fixture, debt, KEY).await;
    let admin = fixture.database.client().database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["delete"], "errorCode": 2_i32},
        })
        .await
        .unwrap();
    let rejected = fixture
        .store
        .outbox_debts()
        .finish_claim(&claim, evidence.clone(), DateTime::now().timestamp_millis())
        .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(
        matches!(rejected, Err(WriterError::Mongo(_))),
        "{rejected:?}"
    );
    assert_eq!(
        rows.find_one(row_filter.clone()).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        custody.find_one(custody_filter.clone()).await.unwrap(),
        Some(original_material),
    );
    assert_eq!(
        revocations.find_one(custody_filter.clone()).await.unwrap(),
        Some(original_revocation),
    );
    let blocked = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blocked.status, SandboxStatus::Retiring);
    assert_eq!(blocked.runtime, fixture.parent.runtime);
    assert!(blocked.purge_after.is_none());
    assert_eq!(
        fixture.publish(DateTime::now().timestamp_millis()).await,
        RetirementPublication::Pending
    );

    let reopened = MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
        .await
        .unwrap();
    let now = DateTime::now().timestamp_millis();
    assert_eq!(
        reopened
            .outbox_debts()
            .finish_claim(&claim, evidence, now)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert!(custody
        .find_one(custody_filter.clone())
        .await
        .unwrap()
        .is_none());
    assert!(revocations
        .find_one(custody_filter)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        issuance.find_one(audit_filter).await.unwrap(),
        Some(original_issuance)
    );
    let settled = rows.find_one(row_filter).await.unwrap().unwrap();
    assert!(matches!(settled.get("settlement"), Some(Bson::Document(_))));
    let retired = fixture.assert_retired(now).await;
    assert_eq!(
        retired.purge_after.as_deref(),
        Some(retired.work.ready_at.as_str())
    );
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        1
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custody_that_appears_after_the_grace_check_blocks_purge_until_revoked() {
    use crate::store::account_erasure::PurgeOutcome;
    use futures_util::TryStreamExt as _;

    const LATE_KEY: &str = "fixture-late-provider-key";
    const LATE_MINT: &str = "mint_00000000-0000-4000-8000-000000000002";
    let mut fixture = Fixture::open().await;
    let due = fixture.due(DateTime::now().timestamp_millis()).await;
    let [original_credential] = due.as_slice() else {
        panic!("expected the original credential debt");
    };
    fixture.revoke(original_credential, 204).await;
    let published_at = DateTime::now().timestamp_millis();
    let retired = fixture.assert_retired(published_at).await;
    let purge_at = retired.purge_after.as_deref().unwrap();
    assert_eq!(purge_at, retirement_time(published_at, GRACE).unwrap());
    let early = retirement_time(published_at, GRACE - Duration::from_secs(1)).unwrap();
    assert!(matches!(
        fixture
            .store
            .purge_sandbox_with_outcome(&retired.id, retired.revision, &early)
            .await,
        Err(SandboxStoreError::Conflict)
    ));

    let parents = fixture.database.collection::<Document>("sandboxes");
    let parent_query = doc! {"_id": retired.id.as_str()};
    let original_parent = parents
        .find_one(parent_query.clone())
        .await
        .unwrap()
        .unwrap();
    let debts = fixture.database.collection::<Document>("outbox_debts");
    let original_query = doc! {
        "sandbox_id": retired.id.as_str(),
        "retirement_credential_supplement": {"$exists": false},
    };
    let original_debts: Vec<Document> = debts
        .find(original_query.clone())
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let events = fixture
        .store
        .sandbox_events(&retired.id, 0, 50)
        .await
        .unwrap();

    let target = RetireTarget {
        sandbox_id: &fixture.receipt.sandbox_id,
        owner: &fixture.receipt.owner,
        op_id: &fixture.receipt.op_id,
        write_fence: fixture.receipt.op_fence,
    };
    assert!(fixture
        .store
        .check_retirement_removal(&target, Some(purge_at))
        .await
        .unwrap());
    assert!(fixture
        .store
        .due_sandbox_work(purge_at, 8)
        .await
        .unwrap()
        .contains(&retired.id));

    let mut late = fixture.parent.clone();
    let authority = late.credential.current.as_mut().unwrap();
    authority.generation = 2;
    authority.provider_state_version = 2;
    authority.provider_key_id = LATE_KEY.into();
    seed_key_material(&fixture.database, &late).await;
    let changed = fixture
        .database
        .collection::<Document>("sandbox_credential_issuance")
        .update_one(
            parent_query.clone(),
            doc! {
                "$set": {"record.generation": 2_i64, "record.operation_id": LATE_MINT},
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.matched_count, 1);

    for _ in 0..2 {
        assert_eq!(
            fixture
                .store
                .purge_sandbox_with_outcome(&retired.id, retired.revision, purge_at)
                .await
                .unwrap(),
            PurgeOutcome::Deferred
        );
    }
    let surviving = fixture
        .store
        .get_sandbox(&retired.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(surviving.status, SandboxStatus::Retired);
    assert_eq!(surviving.purge_after, retired.purge_after);
    assert_eq!(
        fixture
            .store
            .sandbox_events(&retired.id, 0, 50)
            .await
            .unwrap(),
        events
    );
    let surviving_row = parents.find_one(parent_query).await.unwrap().unwrap();
    for field in ["retirement_seal", "retirement_expected_debt_groups"] {
        assert!(original_parent.contains_key(field));
        assert_eq!(surviving_row.get(field), original_parent.get(field));
    }
    let surviving_debts: Vec<Document> = debts
        .find(original_query)
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(surviving_debts, original_debts);
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{LATE_KEY}")),
        0
    );

    let due = fixture.due(DateTime::now().timestamp_millis()).await;
    let [supplemental] = due.as_slice() else {
        panic!("exactly one supplemental debt must be due");
    };
    assert_eq!(supplemental.owner_id, retired.owner);
    assert_eq!(supplemental.origin_fence, Some(fixture.receipt.op_fence));
    assert_eq!(
        supplemental.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Key {
            provider_identity: fixture.provider.0.provider_identity(),
            provider_key_id: LATE_KEY.into(),
        }])
    );
    assert_eq!(
        surviving_row
            .get_array("retirement_credential_supplement_keys")
            .unwrap(),
        &[Bson::String(supplemental.debt_key.clone())]
    );
    let claim = claim(&fixture, supplemental).await;
    let evidence = settle_at_provider(&mut fixture, supplemental, LATE_KEY).await;
    assert_eq!(
        fixture
            .store
            .outbox_debts()
            .finish_claim(&claim, evidence, DateTime::now().timestamp_millis())
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(
        fixture
            .store
            .purge_sandbox_with_outcome(&retired.id, retired.revision, purge_at)
            .await
            .unwrap(),
        PurgeOutcome::Purged
    );
    assert!(fixture
        .store
        .get_sandbox(&retired.id)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{LATE_KEY}")),
        1
    );
    fixture.database.drop().await.unwrap();
}
