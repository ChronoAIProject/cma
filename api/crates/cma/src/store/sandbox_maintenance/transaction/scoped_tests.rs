use super::*;
use crate::store::{
    sandbox_maintenance::mongo_integration_tests::database,
    sandbox_mongo_integration_tests::sandbox_lifecycle_tests::{
        active_pause_fixture, assert_parked_cohort,
    },
};
use layer2_core::sandbox::store::{
    AgentStore, InactivityPauseCause, SandboxInactivityPauseRequest, SandboxMaintenanceStore,
    SandboxStore,
};
use layer2_core::sandbox::AgentStatus;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn inactivity_parks_segmented_agents_in_the_evidence_transaction() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (parent, agents) = active_pause_fixture(&store, "scoped_maintenance").await;
    let request = SandboxInactivityPauseRequest {
        sandbox_id: parent.id.clone(),
        requested_at: "2026-12-01T12:00:00Z".into(),
        pause_after_seconds: 900,
        auto_pause_enabled: false,
        expected_policy_revision: None,
        cause: InactivityPauseCause::Inactivity,
    };
    let mut session = client.start_session().await.unwrap();
    let staged = attempt(
        &store,
        &MaintenanceRequest::Inactivity(request.clone()),
        &mut session,
        IntegrityFailurePolicy::ReportOnly,
    )
    .await
    .unwrap();
    assert_eq!(staged.outcome, SandboxMaintenanceOutcome::Scheduled);
    assert_eq!(staged.sandbox.status, SandboxStatus::Pausing);
    let lease = staged.sandbox.in_flight_operation().unwrap();
    for agent in &agents {
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .session(&mut session)
            .await
            .unwrap()
            .unwrap();
        let parked = crate::store::agents::read_agent(&row).unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(parked.operation_lease().unwrap().op_id, lease.op_id);
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
    }
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().as_ref(),
        Some(&parent)
    );
    session.abort_transaction().await.unwrap();

    assert_eq!(
        store
            .schedule_inactivity_pause(request.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled,
    );
    let paused = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let lease = paused.in_flight_operation().unwrap();
    assert_parked_cohort(&store, &agents, lease).await;
    assert_eq!(
        store.schedule_inactivity_pause(request).await.unwrap(),
        SandboxMaintenanceOutcome::AlreadyScheduled,
    );
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(paused));
    client.database(&name).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rotation_evidence_requires_live_lease_and_owner_epoch() {
    let (client, name, store) = database().await;
    let image = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let (previous, ctx) = store.seed_active_image_update_fixture(image).await;
    let current = store.get_sandbox(&previous.id).await.unwrap().unwrap();
    assert_eq!(current.status, SandboxStatus::Rotating);
    let collection = &store.sandboxes;
    let filter = doc! {"_id": previous.id.as_str()};
    let original = collection.find_one(filter.clone()).await.unwrap().unwrap();

    for (field, owner_epoch, reason) in [
        ("", 2, LifecycleRejection::Superseded),
        ("op_fence", 1, LifecycleRejection::StaleFence),
        ("lease_until_ms", 1, LifecycleRejection::Superseded),
        ("deadline_at_ms", 1, LifecycleRejection::Superseded),
    ] {
        let mut session = client.start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .unwrap();
        let mut observed = ctx.lease.clone();
        match field {
            "op_fence" => observed.op_fence += 1,
            "lease_until_ms" | "deadline_at_ms" => {
                let mut raw = bson::serialize_to_document(&ctx.lease).unwrap();
                raw.insert(field, 1_i64);
                observed = bson::deserialize_from_document(raw.clone()).unwrap();
                collection
                    .update_one(filter.clone(), doc! {"$set": {"op_lease": raw}})
                    .session(&mut session)
                    .await
                    .unwrap();
            }
            _ => {}
        }
        assert!(
            matches!(
                write_rotation_evidence(&store, &mut session, &current, &observed, owner_epoch).await,
                Err(ApplyError::Lifecycle(actual)) if actual == reason
            ),
            "{field}"
        );
        session.abort_transaction().await.unwrap();
        assert_eq!(
            collection.find_one(filter.clone()).await.unwrap(),
            Some(original.clone())
        );
    }
    let mut session = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    write_rotation_evidence(&store, &mut session, &current, &ctx.lease, 1)
        .await
        .unwrap();
    session.abort_transaction().await.unwrap();
    client.database(&name).drop().await.unwrap();
}
