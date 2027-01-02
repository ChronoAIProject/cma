//! The account erasure gate reads a Mint intent written by the admitted
//! production writer and proves it against the issuer's owner inventory.
use super::*;
use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
use crate::store::account_erasure::executor::tests::Runtime;
use crate::store::account_erasure::executor::{ErasureExecutor, IssuerKeyAuthority};
use crate::store::account_erasure::Options;

const KEYS_PATH: &str = "/api/v1/api-keys";

/// Run the gate while the fake issuer answers each owner listing in turn.
async fn gate_with_listings(
    f: &mut Fixture,
    erasure: &ErasureExecutor,
    listings: Vec<Value>,
) -> bool {
    let (owner, sandbox) = (f.claim.owner.clone(), f.claim.clone());
    let peer = &mut f.peer;
    let (released, ()) = tokio::join!(erasure.sandbox_released_for_test(&owner, &sandbox), async {
        for listing in listings {
            let exchange = peer.next().await;
            assert_eq!(exchange.uri.path(), KEYS_PATH);
            exchange.json(listing);
        }
    });
    released.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn erasure_gate_proves_an_admitted_mint_against_the_owner_inventory() {
    let mut f = Fixture::new("erasure_admitted_mint").await;
    let operation = f.operation.clone().unwrap();
    let lease = &operation.lease;
    let intent = CredentialIssuance {
        operation_id: operation.keys().credential_issuance_key().to_string(),
        sandbox_id: f.claim.id.clone(),
        owner: f.claim.owner.clone(),
        generation: f.claim.credential.next_generation().unwrap(),
        identity: IssuanceIdentity::Prepared {
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        },
        owner_authority: None,
        original_holder: lease.owner_member.clone(),
        original_fence: lease.originating_fence(),
        created_at: at(0),
        next_check_at: at(0),
        state: IssuanceState::Unknown,
    };
    // The production admitted writer, with its derived issuance key and fence.
    assert!(f
        .custody
        .reserve_issued_credential(
            &f.claim,
            CredentialIssuanceFence::Create(&operation),
            &intent
        )
        .await
        .unwrap());
    let erasure = ErasureExecutor::new(
        f.client.database(&f.name),
        Arc::new(MongoSandboxStore::open(&f.client, &f.name).await.unwrap()),
        Arc::new(Runtime::default()),
        Arc::new(IssuerKeyAuthority {
            issuer: f.issuer.clone(),
            grants: Arc::new(Tokens),
            auth: Arc::new(
                crate::store::MongoAuthStore::handles(
                    &f.client.database(&f.name),
                    "work-contract",
                    &f.key,
                )
                .unwrap(),
            ),
        }),
        Options {
            billing_enabled: false,
            allocation_rollups_enabled: Some(false),
            agent_shared_observation: Some(false),
            retain_legal_consents: false,
            sandbox_claims: false,
            sandbox_claim_operations: None,
            transaction_drain_minimum_secs: 120,
            drain_qualification: None,
        },
        "work-contract".into(),
    );
    let minted = format!("cma:work-contract:{}", intent.operation_id);
    // An active key matched only by the nested Mint operation holds the gate.
    let active = json!([{"id": "minted-key", "name": minted, "is_active": true}]);
    assert!(!gate_with_listings(&mut f, &erasure, vec![active]).await);
    // A fresh complete inventory without it clears the gate.
    assert!(gate_with_listings(&mut f, &erasure, vec![json!([])]).await);
    // A late provider key staged beside the record is checked by exact ID,
    // even after the provider renamed it.
    f.client
        .database(&f.name)
        .collection::<Document>("sandbox_credential_issuance")
        .update_one(
            doc! {"_id": f.claim.id.as_str()},
            doc! {"$set": {"late_provider_key_id": "late-key"}},
        )
        .await
        .unwrap();
    let renamed = json!([{"id": "late-key", "name": "renamed-key", "is_active": true}]);
    assert!(!gate_with_listings(&mut f, &erasure, vec![renamed.clone(), renamed]).await);
    // Confirmed absence of both clears it again.
    assert!(gate_with_listings(&mut f, &erasure, vec![json!([]), json!([])]).await);
    f.cleanup().await;
}
