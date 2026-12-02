use super::*;

use crate::auth::persistence::SecretValue;
use crate::sandbox::CredentialMaterial;
use crate::store::{
    finalize_retired_credential_custody,
    outbox_debts::{
        decode_sealed_credential_authority, DebtCandidate, SealedCredentialAuthority, WriterError,
        CREDENTIAL_ISSUANCE_AUTHORITY,
    },
    MongoSandboxCredentialStore,
};
use layer2_core::sandbox::store::{SandboxEventStore as _, SandboxStore as _};
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialAuthority,
    SandboxCredentialSource, ServiceConnectionSelection,
};
use layer2_core::ServiceId;
use mongodb::Database;
use sha2::{Digest, Sha256};

const KEY: &str = "fixture-original-key";
pub(super) const CONNECTION: &str = "fixture-original-connection";

pub(super) fn configure_original_connection(parent: &mut Sandbox) -> [u8; 32] {
    let service = ServiceId::new(crate::trigger::GITHUB_SERVICE);
    parent.profile.content.service_scopes = vec![service.clone()];
    parent.credential.reaches = vec![service.clone()];
    parent.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service,
                connection_id: CONNECTION.into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "fixture/private-project".into(),
        },
    };
    parent.credential.current.as_mut().unwrap().provider_key_id = KEY.into();

    let mut scope = Sha256::new();
    scope.update(b"cma-retirement-service-scope-v1");
    scope.update((CONNECTION.len() as u64).to_be_bytes());
    scope.update(CONNECTION.as_bytes());
    scope.finalize().into()
}

pub(super) async fn seed(database: &Database, parent: &Sandbox) {
    let custody =
        MongoSandboxCredentialStore::open_maintenance_fixture(database.client(), database.name())
            .await;
    custody
        .seed_managed_material_fixture(&CredentialMaterial {
            source: parent.credential.source.clone(),
            github_route: Some(layer3_adapter::GithubCredentialRoute {
                service_id: CONNECTION.into(),
                catalog_id: "fixture-github-catalog".into(),
                other_services: Vec::new(),
                repository_scope: None,
            }),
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
    let issuance = database.collection::<Document>("sandbox_credential_issuance");
    let materials = database.collection::<Document>("sandbox_credentials");
    let issuance_filter = doc! {"_id": parent.id.as_str()};
    let material_filter = doc! {"sandbox_id": parent.id.as_str(), "provider_key_id": KEY};
    let before = store.get_sandbox(&parent.id).await.unwrap();
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    for (rows, filter, change) in [
        (
            &issuance,
            &issuance_filter,
            doc! {"$unset": {"document_schema_version": ""}},
        ),
        (
            &issuance,
            &issuance_filter,
            doc! {"$set": {"record.operation_id": "malformed-mint"}},
        ),
        (
            &materials,
            &material_filter,
            doc! {"$set": {"document_schema_version": -1_i64}},
        ),
        (
            &materials,
            &material_filter,
            doc! {"$set": {"source": {"kind": "provided", "key_sha256": "a".repeat(64)}}},
        ),
        (
            &materials,
            &material_filter,
            doc! {"$unset": {"github_route": ""}},
        ),
        (
            &materials,
            &material_filter,
            doc! {"$set": {"github_route.service_id": "fixture-unrelated-connection"}},
        ),
    ] {
        let original = rows.find_one(filter.clone()).await.unwrap().unwrap();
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
    let key_authority = authority
        .targets
        .iter()
        .find(|entry| matches!(entry.target, CredentialTarget::Key { .. }))
        .unwrap();
    assert_eq!(key_authority.connection_ref.as_deref(), Some(CONNECTION));

    credentials
        .update_one(
            filter.clone(),
            doc! {
                "$set": {"github_route.service_id": "fixture-unrelated-connection"},
            },
        )
        .await
        .unwrap();
    let mut session = credential_transaction(database, parent).await;
    assert!(matches!(
        finalize_retired_credential_custody(&mut session, database, debt, Some(authority)).await,
        Err(WriterError::Invalid("retired credential custody authority"))
    ));
    session.abort_transaction().await.unwrap();
    let wrong_route = credentials.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        wrong_route
            .get_document("github_route")
            .unwrap()
            .get_str("service_id")
            .unwrap(),
        "fixture-unrelated-connection"
    );
    credentials
        .replace_one(filter.clone(), original.clone())
        .await
        .unwrap();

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
    let immutable = debts
        .find_one(doc! {"_id": debt_key})
        .await
        .unwrap()
        .unwrap();
    let mut duplicate = immutable.clone();
    let targets = duplicate
        .get_document_mut("payload")
        .unwrap()
        .get_array_mut("targets")
        .unwrap();
    targets.push(targets[0].clone());
    assert!(decode_sealed_credential_authority(&duplicate).is_err());

    let mut malformed = authority.clone();
    let key_entry = malformed
        .targets
        .iter_mut()
        .find(|entry| matches!(entry.target, CredentialTarget::Key { .. }))
        .unwrap();
    key_entry.issuance.as_mut().unwrap().mint_op_id = "malformed-mint".into();
    let mut malformed_row = immutable;
    malformed_row.insert(
        CREDENTIAL_ISSUANCE_AUTHORITY,
        bson::serialize_to_document(&malformed).unwrap(),
    );
    assert!(decode_sealed_credential_authority(&malformed_row).is_err());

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
