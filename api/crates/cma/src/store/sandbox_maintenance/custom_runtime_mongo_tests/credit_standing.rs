use super::*;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use cma_core_store::credit_standing::CreditAdmission;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn queued_image_rotation_checks_fresh_standing_and_replays_its_revive() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let paused = store
        .seed_retained_paused_sandbox("sbx-credit-image-rotation")
        .await;
    let mut queued = paused.clone();
    let target = image('b');
    let at = layer2_core::now_rfc3339();
    assert!(queued
        .request_runtime_update(target.clone(), false, at.clone())
        .unwrap());
    store.save_sandbox(paused.revision, queued).await.unwrap();
    let queued = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    let request = SandboxImageRotationRequest {
        sandbox_id: paused.id.clone(),
        requested_at: at,
        expected_runtime_version: target.clone(),
    };
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Unavailable));
    store.install_credit_standing(standing.clone()).unwrap();

    assert!(matches!(
        store.schedule_image_rotation(request.clone()).await,
        Err(SandboxStoreError::Unavailable(message))
            if message == "owner credit standing is unavailable"
    ));
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(queued));
    assert!(store
        .sandbox_events(&paused.id, 0, 10)
        .await
        .unwrap()
        .is_empty());

    standing.set(CreditAdmission::Allowed);
    assert_eq!(
        store
            .schedule_image_rotation(request.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled,
    );
    let admitted = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(admitted.status, SandboxStatus::Reviving);
    assert_eq!(admitted.pending_followup_update(), Some(target.as_str()));
    assert_eq!(
        store.sandbox_events(&paused.id, 0, 10).await.unwrap().len(),
        1
    );
    let calls = vec![
        ("preflight", paused.owner.clone()),
        ("session", paused.owner.clone()),
    ]
    .repeat(2);
    assert_eq!(standing.calls(), calls);

    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        store.schedule_image_rotation(request).await.unwrap(),
        SandboxMaintenanceOutcome::AlreadyScheduled,
    );
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(admitted));
    assert_eq!(standing.calls(), calls);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custom_migration_checks_fresh_standing_and_preserves_exact_replay() {
    let (client, name, mut store) = database().await;
    store.runtime_migration_enabled = true;
    let original = insert_paused(&store, "sbx_custom_credit").await;
    let request = admission(&original);
    install_policy(&mut store, &request);
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Restricted));
    store.install_credit_standing(standing.clone()).unwrap();

    assert_eq!(
        store.admit_custom_runtime_migration(request.clone()).await,
        Err(SandboxStoreError::CreditRestricted),
    );
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(original.clone()),
    );
    assert!(store
        .sandbox_events(&original.id, 0, 10)
        .await
        .unwrap()
        .is_empty());

    standing.set(CreditAdmission::Allowed);
    let admitted = store
        .admit_custom_runtime_migration(request.clone())
        .await
        .unwrap();
    assert_revive_first_leg(
        &store,
        &original,
        &admitted,
        &request.migration.target_image,
    )
    .await;
    let calls = vec![
        ("preflight", original.owner.clone()),
        ("session", original.owner.clone()),
    ]
    .repeat(2);
    assert_eq!(standing.calls(), calls);

    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        store.admit_custom_runtime_migration(request).await,
        Ok(admitted),
    );
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(standing.calls(), calls);
    client.database(&name).drop().await.unwrap();
}
