use super::*;

use crate::auth::persistence::SecretValue;
use crate::sandbox::CredentialMaterial;
use crate::store::{
    finalize_retired_credential_custody,
    outbox_debts::{
        DebtCandidate, SealedCredentialAuthority, WriterError, CREDENTIAL_ISSUANCE_AUTHORITY,
    },
    MongoSandboxCredentialStore,
};
use layer2_core::sandbox::store::{SandboxEventStore as _, SandboxStore as _};
use layer2_core::sandbox::SandboxCredentialAuthority;
use mongodb::Database;

const KEY: &str = "fixture-original-key";

pub(super) async fn seed(database: &Database, parent: &Sandbox) {
    let custody =
        MongoSandboxCredentialStore::open_maintenance_fixture(database.client(), database.name())
            .await;
    custody
        .seed_managed_material_fixture(&CredentialMaterial {
            source: parent.credential.source.clone(),
            github_route: None,
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            authority: SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: KEY.into(),
                provider_state_version: 1,
                issued_at: "2025-03-01T00:00:00Z".into(),
                expires_at: "2025-03-02T00:00:00Z".into(),
                grant_fingerprint: "e".repeat(64),
            },
            value: SecretValue::new("synthetic-custody-value".into()),
        })
        .await;
}

pub(super) async fn reject_malformed_issuance(
    database: &Database,
    store: &MongoSandboxStore,
    parent: &Sandbox,
    request: &RetireRequest<'_>,
) {
    let rows = database.collection::<Document>("sandbox_credential_issuance");
    let filter = doc! {"_id": parent.id.as_str()};
    let original = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let before = store.get_sandbox(&parent.id).await.unwrap();
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    for change in [
        doc! {"$unset": {"document_schema_version": ""}},
        doc! {"$set": {"record.operation_id": "malformed-mint"}},
    ] {
        rows.update_one(filter.clone(), change).await.unwrap();
        assert!(store
            .seal_retirement_with_wake(request, |_, _| panic!("malformed issuance woke Outbox"))
            .await
            .is_err());
        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), before);
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 50).await.unwrap(),
            events
        );
        rows.replace_one(filter.clone(), original.clone())
            .await
            .unwrap();
    }
}

pub(super) async fn prove_finalization(
    database: &Database,
    store: &MongoSandboxStore,
    parent: &Sandbox,
    debt_key: &str,
    authority: &SealedCredentialAuthority,
) {
    let writer = store.outbox_debts();
    let candidates = writer
        .due_in(
            &[layer2_core::sandbox_shard_id(parent.id.as_str())],
            1_800_000_000_000,
            8,
        )
        .await
        .unwrap();
    let debt = candidates
        .iter()
        .find(|debt| debt.debt_key == debt_key)
        .unwrap();
    let credentials = database.collection::<Document>("sandbox_credentials");
    let filter = doc! {"sandbox_id": parent.id.as_str(), "provider_key_id": KEY};
    let original = credentials.find_one(filter.clone()).await.unwrap().unwrap();
    let mut session = credential_transaction(database, parent).await;
    let mut unlinked = debt.clone();
    unlinked.debt_key = "unlinked-credential-debt".into();
    assert!(matches!(
        finalize_retired_credential_custody(&mut session, database, &unlinked, Some(authority))
            .await,
        Err(WriterError::Superseded)
    ));
    finalize_retired_credential_custody(&mut session, database, debt, Some(authority))
        .await
        .unwrap();
    assert!(credentials
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .is_none());
    session.abort_transaction().await.unwrap();
    assert_eq!(
        credentials.find_one(filter.clone()).await.unwrap(),
        Some(original.clone())
    );

    // An inherited row has the same immutable Key target but lacks the
    // additive per-generation authority. Its local issuance must still match.
    let debts = database.collection::<Document>("outbox_debts");
    debts
        .update_one(
            doc! {"_id": debt_key},
            doc! {"$unset": {CREDENTIAL_ISSUANCE_AUTHORITY: ""}},
        )
        .await
        .unwrap();
    let mut foreign_generation = original.clone();
    foreign_generation.insert("generation", 2_i64);
    foreign_generation.insert("_id", format!("{}:{:020}", parent.id.as_str(), 2));
    credentials.delete_one(filter.clone()).await.unwrap();
    credentials.insert_one(&foreign_generation).await.unwrap();
    let mut session = credential_transaction(database, parent).await;
    assert!(matches!(
        finalize_retired_credential_custody(&mut session, database, debt, None).await,
        Err(WriterError::Invalid("retired credential custody authority"))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(
        credentials.find_one(filter.clone()).await.unwrap(),
        Some(foreign_generation)
    );

    credentials.delete_one(filter.clone()).await.unwrap();
    let mut unrelated = original.clone();
    unrelated.insert("provider_key_id", "fixture-unrelated-key");
    let unrelated_filter = doc! {
        "sandbox_id": parent.id.as_str(),
        "provider_key_id": "fixture-unrelated-key",
    };
    credentials.insert_one(&unrelated).await.unwrap();
    settle_historical(database, parent, debt).await;
    assert_eq!(
        credentials
            .find_one(unrelated_filter.clone())
            .await
            .unwrap(),
        Some(unrelated)
    );
    credentials.delete_one(unrelated_filter).await.unwrap();
    credentials.insert_one(original).await.unwrap();
    settle_historical(database, parent, debt).await;
    assert!(credentials.find_one(filter).await.unwrap().is_none());
    debts
        .update_one(
            doc! {"_id": debt_key},
            doc! {"$set": {
                CREDENTIAL_ISSUANCE_AUTHORITY: bson::serialize_to_document(authority).unwrap(),
            }},
        )
        .await
        .unwrap();
}

async fn settle_historical(database: &Database, parent: &Sandbox, debt: &DebtCandidate) {
    let mut session = credential_transaction(database, parent).await;
    finalize_retired_credential_custody(&mut session, database, debt, None)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
}

async fn credential_transaction(database: &Database, parent: &Sandbox) -> ClientSession {
    let mut session = database.client().start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    let changed = database.collection::<Document>("sandboxes").update_one(
        doc! {"_id": parent.id.as_str(), "owner": parent.owner.as_str(), "status": "retiring", "owner_slot_released": true},
        doc! {"$set": {"owner_slot_released": true}},
    ).session(&mut session).await.unwrap();
    assert_eq!(changed.matched_count, 1);
    session
}
