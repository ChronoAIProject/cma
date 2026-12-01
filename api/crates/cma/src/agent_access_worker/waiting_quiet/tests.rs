use std::sync::atomic::{AtomicUsize, Ordering};

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentStore, SandboxEventStore, SandboxStore};
use layer2_core::sandbox::SandboxReviveCause;
use mongodb::bson::{doc, serialize_to_document, DateTime, Document};

use super::*;
use crate::store::agent_access_requests::tests::approved_fixture;

async fn observe_waiting(
    store: &MongoSandboxStore,
    approved: &AgentAccessRecord,
    sandbox: &Sandbox,
) {
    let calls = AtomicUsize::new(0);
    let before_events = store.sandbox_events(&sandbox.id, 0, 100).await.unwrap();
    store.verify_access_request_lineage(approved).await.unwrap();
    schedule(store, approved, sandbox, async {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    })
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.read_access_request(&approved.id).await.unwrap(),
        Some(approved.clone())
    );
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );
    assert_eq!(
        store.sandbox_events(&sandbox.id, 0, 100).await.unwrap(),
        before_events
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approved_access_waits_for_owner_resume_then_updates_the_live_runtime() {
    let (client, database, store, approved) = approved_fixture().await;
    let active = store
        .get_sandbox(&approved.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let pause = ActiveOpLease::successor(
        active.operation_lease(),
        format!("pause:{}", active.id),
        MajorOpKind::PauseSandbox,
        "fixture-worker".into(),
        DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let mut pausing = active.clone();
    pausing
        .begin_pause(at.clone(), None, pause.clone())
        .unwrap();
    store
        .save_sandbox(active.revision, pausing.clone())
        .await
        .unwrap();
    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let admitted = rows
        .update_one(
            doc! {
                "_id": pausing.id.as_str(),
                "status": "pausing",
                "revision": i64::try_from(pausing.revision).unwrap(),
            },
            doc! {"$set": {"op_lease": serialize_to_document(&pause).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(admitted.matched_count, 1);
    observe_waiting(&store, &approved, &pausing).await;

    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at)
        .unwrap();
    assert!(paused.in_flight_operation().is_none());
    store
        .save_sandbox(pausing.revision, paused.clone())
        .await
        .unwrap();
    observe_waiting(&store, &approved, &paused).await;

    // Restart observes the same owner approval and remains paused. No grant,
    // revival receipt or callback is invented while waiting for the owner.
    let restarted = MongoSandboxStore::open(&client, &database).await.unwrap();
    observe_waiting(&restarted, &approved, &paused).await;
    assert!(approved.progress.pause_operation_id.is_none());
    assert!(approved.progress.revive_operation_id.is_none());
    assert!(approved.progress.notification_command_id.is_none());

    // Model the lifecycle worker's completed owner-initiated resume. The access
    // worker sees Active again and atomically schedules hot credential delivery.
    let at = layer2_core::now_rfc3339();
    let revive = ActiveOpLease::successor(
        paused.operation_lease(),
        format!("revive:{}", paused.id),
        MajorOpKind::ReviveSandbox,
        pause.owner_member,
        DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let mut reviving = paused.clone();
    reviving
        .begin_revive(
            SandboxReviveCause::ExplicitRequest,
            at.clone(),
            revive.clone(),
        )
        .unwrap();
    restarted
        .save_sandbox(paused.revision, reviving.clone())
        .await
        .unwrap();
    let admitted = rows
        .update_one(
            doc! {
                "_id": reviving.id.as_str(),
                "status": "reviving",
                "revision": i64::try_from(reviving.revision).unwrap(),
                "op_lease.op_fence": i64::try_from(pause.op_fence).unwrap(),
            },
            doc! {"$set": {"op_lease": serialize_to_document(&revive).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(admitted.matched_count, 1);
    observe_waiting(&restarted, &approved, &reviving).await;

    let mut resumed = reviving.clone();
    let mut binding = reviving.retained_runtime_binding().unwrap().clone();
    let generation = binding.provision_generation.unwrap() + 1;
    binding.provision_generation = Some(generation);
    binding.boot_id = Some("c".repeat(32));
    binding.bound_at.clone_from(&at);
    resumed.lifecycle.runtime_generation_high_water = generation;
    resumed
        .publish_same_image_revival(&revive, binding, at)
        .unwrap();
    restarted
        .save_sandbox(reviving.revision, resumed.clone())
        .await
        .unwrap();
    let mut requester = restarted
        .get_agent(&approved.requester.agent_id)
        .await
        .unwrap()
        .unwrap();
    let revision = requester.revision;
    requester.conversation.runtime_generation = Some(generation);
    requester.revision += 1;
    restarted.save_agent(revision, requester).await.unwrap();
    schedule(&restarted, &approved, &resumed, async { Ok(true) })
        .await
        .unwrap();
    let scheduled = restarted
        .read_access_request(&approved.id)
        .await
        .unwrap()
        .unwrap();
    let parent = restarted.get_sandbox(&resumed.id).await.unwrap().unwrap();
    assert_eq!(scheduled.phase, Phase::Updating);
    assert_eq!(scheduled.decision, approved.decision);
    assert_eq!(scheduled.requester, approved.requester);
    assert_eq!(scheduled.lease, approved.lease);
    assert_eq!(parent.status, SandboxStatus::Active);
    assert_eq!(parent.runtime, resumed.runtime);
    assert_eq!(parent.lifecycle, resumed.lifecycle);
    assert!(parent.in_flight_operation().is_none());
    assert_eq!(parent.operation_lease(), Some(&revive));
    assert_eq!(
        scheduled.progress.sandbox_operation_fence,
        Some(revive.op_fence)
    );
    assert!(scheduled.progress.pause_operation_id.is_none());
    let hot = scheduled.progress.hot_update.as_ref().unwrap();
    assert_eq!(Some(&hot.runtime), resumed.runtime.as_ref());
    assert_eq!(
        hot.lifecycle_next_authority,
        resumed.lifecycle.next_authority
    );
    assert!(scheduled.progress.revive_operation_id.is_none());
    assert!(scheduled.progress.notification_command_id.is_none());
    client.database(&database).drop().await.unwrap();
}
