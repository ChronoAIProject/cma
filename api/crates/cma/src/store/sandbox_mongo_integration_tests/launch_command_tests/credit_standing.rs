use super::*;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use cma_core_store::credit_standing::CreditAdmission;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn launch_grant_repair_checks_fresh_credit_and_replays_without_rechecking() {
    let (client, name) = database("launch_repair_credit").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let failed = admit_failed(&store, "credit", "launch-credit", true).await;
    let command = || {
        SandboxLaunchCommand::repair_service_grant(
            failed.id.clone(),
            failed.owner.clone(),
            "launch-credit".into(),
            MINUTE.into(),
        )
    };
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Restricted));
    store.install_credit_standing(standing.clone()).unwrap();

    let original_events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
    assert_eq!(
        store.schedule_sandbox_launch_command(command()).await,
        Err(SandboxStoreError::CreditRestricted)
    );
    assert_eq!(
        store.get_sandbox(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert_eq!(
        store.sandbox_events(&failed.id, 0, 20).await.unwrap(),
        original_events
    );

    standing.set(CreditAdmission::Allowed);
    let scheduled = store
        .schedule_sandbox_launch_command(command())
        .await
        .unwrap();
    assert!(
        matches!(scheduled, SandboxLaunchCommandResult::Accepted(outcome)
        if outcome.disposition == SandboxLaunchCommandDisposition::Scheduled
            && outcome.sandbox.status == SandboxStatus::Provisioning)
    );
    let committed_events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
    assert_eq!(committed_events.len(), original_events.len() + 1);
    let calls = vec![
        ("preflight", failed.owner.clone()),
        ("session", failed.owner.clone()),
    ]
    .repeat(2);
    assert_eq!(standing.calls(), calls);

    standing.set(CreditAdmission::Restricted);
    let replay = store
        .schedule_sandbox_launch_command(command())
        .await
        .unwrap();
    assert!(
        matches!(replay, SandboxLaunchCommandResult::Accepted(outcome)
        if outcome.disposition == SandboxLaunchCommandDisposition::AlreadyScheduled)
    );
    assert_eq!(
        store.sandbox_events(&failed.id, 0, 20).await.unwrap(),
        committed_events
    );
    assert_eq!(standing.calls(), calls);
    client.database(&name).drop().await.unwrap();
}
