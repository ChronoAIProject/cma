use super::*;

pub(super) async fn native_prepared_claim_guard_retains_exact_authority_and_workspace_proof_scenario(
) {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;

    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let parent = store
        .claimed_prepared_create_fixture(harness.create().await)
        .await;
    let receipt = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.reserved.home, parent.lifecycle.home);
    assert!(receipt.reserved.workspaces[0].is_ready());
    let mut wrong_owner = parent.clone();
    wrong_owner.owner = SubjectId::new("different-owner");
    let mut wrong_origin = parent.clone();
    wrong_origin.origin = SandboxOrigin::Lifecycle {
        operation_id: "different-create".into(),
    };
    let mut wrong_profile = parent.clone();
    wrong_profile.profile.id = SandboxProfileId::generate();
    let ctx = store
        .stage_prepared_create_fixture(&parent, &layer2_core::now_rfc3339(), true)
        .await;
    let sandboxes = database.collection::<Document>("sandboxes");
    for mismatch in [wrong_owner, wrong_origin, wrong_profile] {
        assert!(store
            .read_owned_prepared_create(&mismatch)
            .await
            .unwrap()
            .is_none());
        let SandboxOrigin::Lifecycle { operation_id } = &mismatch.origin else {
            panic!("expected a Lifecycle origin in the mismatch fixture");
        };
        let admission = SandboxAdmission::new(
            mismatch.clone(),
            SandboxAdmissionName::Allocate(mismatch.name.clone()),
            1,
            mismatch.created_at.clone(),
        )
        .unwrap();
        assert_eq!(
            sandboxes
                .update_one(
                    doc! {"_id": parent.id.as_str()},
                    doc! {"$set": {
                        "owner": mismatch.owner.as_str(),
                        "origin_operation_id": operation_id,
                        "admission_fingerprint": admission.admission_fingerprint,
                        "record": mongodb::bson::serialize_to_document(&mismatch).unwrap(),
                    }},
                )
                .await
                .unwrap()
                .matched_count,
            1,
        );
        assert!(store.read_executing_create(&ctx).await.unwrap().is_some());
        assert!(matches!(
            harness
                .worker
                .execute_prepared_create_in_fixture_scope(
                    &store,
                    &provider.controller,
                    &custody,
                    &ctx
                )
                .await,
            Err(PhaseBError::Fatal)
        ));
    }
    assert!(provider.mint_requests().is_empty());
    assert!(harness.actions.snapshot().is_empty());
    assert!(harness.backend.requests().await.is_empty());
    database.drop().await.unwrap();
}
