use super::*;

use crate::outbox::credential::{CredentialRetirement, CredentialSettlement};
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
}

async fn settle_at_provider(fixture: &mut Fixture, debt: &DebtCandidate) -> AttemptResult {
    let DebtPayload::Credentials(targets) = &debt.payload else {
        panic!("expected numbered credential targets");
    };
    let owner = &fixture.parent.owner;
    let grants = Grant(owner.clone());
    let service = CredentialRetirement {
        issuer: fixture.provider.0.as_ref(),
        grants: &grants,
        exact_keys: Some(fixture.provider.as_ref()),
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
                        "revision": 1, "state": "revoked", "key_id": KEY,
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
    let evidence = settle_at_provider(&mut fixture, debt).await;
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
    assert!(custody.find_one(custody_filter).await.unwrap().is_none());
    assert_eq!(
        issuance.find_one(audit_filter).await.unwrap(),
        Some(original_issuance)
    );
    let settled = rows.find_one(row_filter).await.unwrap().unwrap();
    assert!(matches!(settled.get("settlement"), Some(Bson::Document(_))));
    fixture.assert_retired(now).await;
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        1
    );
    fixture.database.drop().await.unwrap();
}
