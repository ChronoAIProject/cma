//! The Runtime Update that recovers an interrupted owner Pause replays that
//! Pause over the pinned roster the cold Create published.
use super::*;
use crate::sandbox::worker_tests::base_creation::ready_slot::start_slot_agents;
use layer2_core::sandbox::store::{
    AgentStore, PageRequest, SandboxLifecycleCommand, SandboxLifecycleCommandStore,
};
use layer2_core::sandbox::{AgentOrigin, AgentStatus};
use layer2_core::DEFAULT_AGENT_PROFILE_ID;

/// Lose the runtime of a Pause in progress and leave the persisted revival
/// unpublished, as `prepare_stalled` does, keeping the parked slot Agent.
async fn stall_pause<S>(
    store: &S,
    backend: &NativeBackend,
    pausing: &Sandbox,
    now: SystemTime,
) -> layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot
where
    S: SandboxReconciliationStore + WorkspaceStore,
{
    let stamp = rfc3339_at(now);
    store
        .recover_runtime_loss(SandboxRuntimeLossRequest {
            sandbox_id: pausing.id.clone(),
            expected_revision: pausing.revision,
            expected_runtime: pausing.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at: stamp.clone(),
        })
        .await
        .unwrap();
    let current = store.get_sandbox(&pausing.id).await.unwrap().unwrap();
    let mut reserved = current.clone();
    let lease = reserved.in_flight_operation().unwrap().clone();
    let source = reserved.retained_home_recovery().unwrap();
    assert!(source.resume_pause.is_some());
    reserved.verify_revive_home(source, &lease).unwrap();
    let generation = reserved.lifecycle.runtime_generation_high_water;
    reserved.lifecycle.runtime_provision =
        Some(layer2_core::sandbox::SandboxRuntimeProvisionReservation {
            operation_id: lease.op_id.clone(),
            generation,
        });
    reserved.work.reset_schedule(stamp.clone());
    reserved.updated_at = stamp.clone();
    reserved.revision += 1;
    reserved.validate().unwrap();
    store
        .save_sandbox(current.revision, reserved.clone())
        .await
        .unwrap();
    let revision = reserved.revision;
    reserved
        .retry_lifecycle(stamp.clone(), &lease.owner_member, lease.op_fence, stamp)
        .unwrap();
    store.save_sandbox(revision, reserved).await.unwrap();
    backend.nonexecuting.store(true, Ordering::SeqCst);
    store
        .unpublished_runtime_recovery_snapshot(&pausing.id)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn update_replay_of_a_retained_pause_admits_the_published_roster() {
    let f = FencedNativeFixture::new().await;
    let created = f.create_with_default_profile_agent().await;
    let active = f
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    let started = start_slot_agents(&f, &active).await;
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            None,
        ))
        .await
        .unwrap();
    let pausing = f.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    let now = SystemTime::now();
    let snapshot = stall_pause(&*f.store, &f.provider.backend, &pausing, now).await;
    let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
        f.adapter(TARGET),
        "test".into(),
    );
    let proof = verifier.verify(&snapshot).await.unwrap();
    let admitted = f
        .store
        .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
            snapshot,
            proof,
            target_runtime_version: TARGET.into(),
            released_runtime: None,
            automatic: false,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    assert!(admitted
        .retained_home_recovery()
        .unwrap()
        .resume_pause
        .is_some());
    record_quiescence(&f, &admitted).await;
    let ctx = f.context(&admitted.id).await;
    // The update publication replays the retained Pause over the roster.
    let resumed = f.drive(&admitted.id, SandboxStatus::Pausing, TARGET).await;
    let successor = resumed.in_flight_operation().unwrap();
    assert_eq!(successor.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(
        successor.op_id,
        ctx.keys()
            .supervisor_operation_key("update.recovery_resume_pause")
            .as_str()
    );
    assert_eq!(started, 1, "the Create publishes one startable slot Agent");
    let agents = f
        .store
        .list_agents(&active.owner, &PageRequest::default())
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|agent| agent.sandbox_id == active.id)
        .collect::<Vec<_>>();
    let [agent] = agents.as_slice() else {
        panic!("exactly the pinned slot Agent: {agents:?}");
    };
    assert_eq!(agent.origin, AgentOrigin::WorkspaceProfile { index: 0 });
    assert_eq!(agent.profile.id.as_str(), DEFAULT_AGENT_PROFILE_ID);
    assert_eq!(agent.status, AgentStatus::Paused);
    f.finish().await;
}
