use super::*;
use crate::sandbox::credential::tests::{sandbox, RoutedCredentialProvider};
use crate::sandbox::credential::{
    CredentialCustodyError, CredentialError, ManagedSandboxCredentials, SandboxCredentialCustody,
};
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::SandboxCredentialSource;
use std::{sync::Arc, time::SystemTime};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn create_credential_admission_preserves_the_saved_custody() {
    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
    let custody = Arc::new(
        MongoSandboxCredentialStore::open_maintenance_fixture(
            &fixture.client,
            &fixture.rows.namespace().db,
        )
        .await,
    );
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let supplied =
        ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let mut row = sandbox();
    row.credential.source = SandboxCredentialSource::Provided {
        key_sha256: supplied.sha256(),
    };
    let stored = ManagedSandboxCredentials::provided_material(
        &row.id,
        &row.owner,
        &row.credential.reaches,
        &supplied,
    )
    .unwrap();
    custody.insert(stored.clone()).await.unwrap();
    let mut retained = stored;
    retained.authority.generation = 7;
    row.credential.key_generation = retained.authority.generation;

    let mut cold = fixture.ctx.clone();
    cold.sandbox_id = row.id.clone();
    cold.lease = ActiveOpLease::successor(
        None,
        "fixture-cold-credential".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-owner-a".into(),
        fixture.now_ms,
    )
    .unwrap();
    let mut prepared = cold.clone();
    prepared.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    let now = SystemTime::now();

    for operation in [&cold, &prepared] {
        assert!(matches!(
            provider
                .controller
                .issue_for_create(&custody, &row, operation, now)
                .await,
            Err(CredentialError::Uncertain)
        ));
    }
    custody.insert(retained.clone()).await.unwrap();

    let mut wrong_id = cold.clone();
    wrong_id.sandbox_id = fixture.ctx.sandbox_id.clone();
    let mut rollback = prepared.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let mut revive = cold.clone();
    revive.lease.op_kind = MajorOpKind::ReviveSandbox;
    let invalid_admission =
        CredentialError::Security("credential issuance does not match the admitted create".into());
    for operation in [&wrong_id, &rollback, &revive] {
        assert_eq!(
            provider
                .controller
                .issue_for_create(&custody, &row, operation, now)
                .await
                .unwrap_err(),
            invalid_admission
        );
    }
    let mut invalid = row.clone();
    invalid.name.clear();
    assert_eq!(
        provider
            .controller
            .issue_for_create(&custody, &invalid, &cold, now)
            .await
            .unwrap_err(),
        invalid_admission
    );

    for operation in [&cold, &prepared] {
        let material = provider
            .controller
            .issue_for_create(&custody, &row, operation, now)
            .await
            .unwrap();
        assert_eq!(material.authority, retained.authority);
        assert!(material.value.expose() == supplied.expose());
    }
    let mut other_owner = row.clone();
    other_owner.owner = layer2_core::SubjectId::new("other-owner");
    assert_eq!(
        provider
            .controller
            .issue_for_create(&custody, &other_owner, &prepared, now)
            .await
            .unwrap_err(),
        CredentialError::Security("credential custody crossed its owner boundary".into())
    );

    let credentials = fixture
        .client
        .database(&fixture.rows.namespace().db)
        .collection::<mongodb::bson::Document>("sandbox_credentials");
    credentials
        .update_one(
            doc! { "sandbox_id": row.id.as_str(), "generation": 7_i64 },
            doc! { "$set": { "document_schema_version": 0_i64 } },
        )
        .await
        .unwrap();
    let Err(CredentialCustodyError::Corrupt(detail)) = custody.get(&row.id, 7).await else {
        panic!("expected corruption from the original credential row");
    };
    assert_eq!(
        provider
            .controller
            .issue_for_create(&custody, &row, &prepared, now)
            .await
            .unwrap_err(),
        CredentialError::Security(detail),
    );
    assert_eq!(
        provider
            .controller
            .issue_for_create(&custody, &invalid, &cold, now)
            .await
            .unwrap_err(),
        invalid_admission,
    );

    let mut managed = sandbox();
    managed.credential.key_generation = 1;
    assert!(matches!(
        provider
            .controller
            .issue_for_create(&custody, &managed, &cold, now)
            .await,
        Err(CredentialError::Uncertain)
    ));
    assert!(provider.mint_requests().is_empty());
    fixture.drop_database().await;
}
