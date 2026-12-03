use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::*;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer3_adapter::hosted::{HostedBackend as _, HostedMutation};
use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};

pub(super) async fn worker_pauses_and_revives_a_sandbox_from_its_held_checkpoint() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let created = fixture.create_without_bootstrap_agents().await;
    let image = NATIVE_POOL_FIXTURE_IMAGE;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, image)
        .await;
    let original = active.runtime.as_ref().unwrap();
    let home = active.lifecycle.home.as_ref().unwrap();
    let provider = fixture.runtime_observations();
    let booted = provider.inventory().await.unwrap();
    let [original_process] = booted.as_slice() else {
        panic!("numbered Create must launch one provider process");
    };
    let old_process = &original_process.handle;
    assert!(provider
        .snapshot(old_process)
        .await
        .unwrap()
        .agents
        .is_empty());
    provider.record_workspace_recovery_requests();

    let store = &fixture.store;
    let shard = layer2_core::sandbox_shard_id(active.id.as_str());
    store
        .schedule_sandbox_lifecycle(
            SandboxLifecycleCommand::pause(
                active.id.clone(),
                active.owner.clone(),
                layer2_core::now_rfc3339(),
                Some("inactive".into()),
            )
            .at_revision(active.revision),
        )
        .await
        .unwrap();
    let pause = store
        .read_admitted_sandbox_operation(&active.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pause.lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(pause.lease.phase, OpExecPhase::Executing);
    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, image)
        .await;
    let settled_pause = paused.operation_lease().unwrap();
    assert_eq!(settled_pause.op_id, pause.lease.op_id);
    assert_eq!(
        settled_pause.originating_fence(),
        pause.lease.originating_fence()
    );
    assert!(paused.in_flight_operation().is_none() && paused.work.lease.is_none());
    assert!(paused.runtime.is_none());
    assert_eq!(paused.lifecycle.home.as_deref(), Some(home.as_ref()));
    assert_eq!(paused.retained_runtime_binding(), Some(original));
    assert_eq!(paused.lifecycle.paused_notice.as_deref(), Some("inactive"));
    assert!(provider.snapshot(old_process).await.is_err());
    assert!(provider.workspace_recovery_requests().is_empty());

    store
        .schedule_sandbox_lifecycle(
            SandboxLifecycleCommand::revive(
                paused.id.clone(),
                paused.owner.clone(),
                layer2_core::now_rfc3339(),
                SandboxReviveCause::ExplicitRequest,
            )
            .at_revision(paused.revision),
        )
        .await
        .unwrap();
    let revive = store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revive.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_ne!(revive.lease.op_id, pause.lease.op_id);
    assert_eq!(revive.lease.phase, OpExecPhase::Executing);
    let revived = fixture
        .drive(&paused.id, SandboxStatus::Active, image)
        .await;
    let settled_revive = revived.operation_lease().unwrap();
    assert_eq!(settled_revive.op_id, revive.lease.op_id);
    assert_eq!(
        settled_revive.originating_fence(),
        revive.lease.originating_fence()
    );
    assert!(revived.in_flight_operation().is_none() && revived.work.lease.is_none());
    assert!(revived.lifecycle.paused_notice.is_none());
    assert_eq!(revived.lifecycle.home.as_deref(), Some(home.as_ref()));
    let current = revived.runtime.as_ref().unwrap();
    assert_eq!(current.runtime_version, original.runtime_version);
    assert_eq!(
        current.provision_generation,
        Some(revive.runtime_generation)
    );
    assert_ne!(current.boot_id, original.boot_id);
    let material = fixture
        .managed_provider()
        .controller
        .material(&revived.id, revived.credential.key_generation)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        revived.credential.current.as_ref(),
        Some(&material.authority)
    );
    assert!(revived.credential.delivered);

    let running = provider.inventory().await.unwrap();
    let [successor_process] = running.as_slice() else {
        panic!("Revive must expose one provider process");
    };
    assert_ne!(&successor_process.handle, old_process);
    assert!(provider.snapshot(old_process).await.is_err());
    let requests = provider.workspace_recovery_requests();
    let [(target, HostedMutation::RestoreAndReopen(restore))] = requests.as_slice() else {
        panic!("expected one retained-Home restore and reopen batch");
    };
    assert_eq!(target, &successor_process.handle);
    assert_eq!(
        restore.provenance.as_ref().unwrap().runtime.boot_id,
        *current.boot_id.as_ref().unwrap()
    );
    assert!(restore.request.agents.is_empty());
    assert!(provider.snapshot(target).await.unwrap().agents.is_empty());
    fixture.finish().await;
}

pub(super) async fn worker_updates_a_retained_image_without_installing_again() {
    let fixture = FencedNativeFixture::new_managed(vec!["printf fixture".into()]).await;
    let provider = fixture.runtime_observations();
    provider.record_credential_requests();
    provider.record_workspace_recovery_requests();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    let original = active.runtime.as_ref().unwrap();
    let bootstrap = provider.bootstrap_requests();
    let [(_, initial)] = bootstrap.as_slice() else {
        panic!("numbered Create must dispatch one Bootstrap");
    };
    assert_eq!(initial.request.install.commands, ["printf fixture"]);

    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let release = PinnedReleasedRuntime::new(target.clone(), None).snapshot();
    let store = fixture
        .store
        .as_ref()
        .clone()
        .enable_agent_ownership("fixture-member".into())
        .await
        .unwrap();
    let rotating = store
        .admit_guarded_manual_runtime_update(&active, &target, &release)
        .await
        .unwrap();
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    let admitted = rotating.in_flight_operation().unwrap();
    assert_eq!(admitted.op_kind, MajorOpKind::UpdateSandboxImage);
    let updated = fixture
        .drive(&active.id, SandboxStatus::Active, &target)
        .await;
    assert_eq!(updated.status, SandboxStatus::Active);
    assert_eq!(updated.lifecycle.home, active.lifecycle.home);
    assert!(updated.in_flight_operation().is_none());
    let settled = updated.operation_lease().unwrap();
    let receipt = store
        .read_settled_image_update(&updated)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.op_id, admitted.op_id);
    assert_eq!(receipt.operation_id, admitted.op_id);
    assert_eq!(settled.originating_fence(), admitted.originating_fence());
    assert_eq!(receipt.origin_fence, admitted.originating_fence());
    assert_eq!(receipt.write_fence, settled.op_fence);
    assert_eq!(settled.phase, OpExecPhase::Executing);
    assert!(!receipt.rollback);
    let successor = updated.runtime.as_ref().unwrap();
    assert_ne!(successor.boot_id, original.boot_id);
    assert!(successor.provision_generation.unwrap() > original.provision_generation.unwrap());
    assert_eq!(successor.runtime_version, target);
    assert_eq!(receipt.actual_image, target);
    assert_eq!(receipt.runtime_id, successor.runtime_id);
    assert_eq!(receipt.boot_id, successor.boot_id);
    assert_eq!(Some(receipt.generation), successor.provision_generation);
    assert_eq!(provider.bootstrap_requests(), bootstrap);

    let events = store.sandbox_events(&active.id, 0, 20).await.unwrap();
    let completion = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Rotating,
        to: SandboxStatus::Active,
    };
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == completion)
            .count(),
        1,
        "the successful Op 8 receipt must have exactly one completion event"
    );
    let requests = provider.workspace_recovery_requests();
    let [(handle, HostedMutation::RestoreAndReopen(restore))] = requests.as_slice() else {
        panic!("expected one restore for the updated receiver");
    };
    let running = provider.inventory().await.unwrap();
    let [process] = running.as_slice() else {
        panic!("the updated Home must expose one provider process");
    };
    assert_eq!(handle, &process.handle);
    let runtime = &restore.provenance.as_ref().unwrap().runtime;
    assert_eq!(runtime.sandbox_id, updated.id.as_str());
    assert_eq!(Some(runtime.boot_id.as_str()), successor.boot_id.as_deref());
    assert_eq!(Some(runtime.generation), successor.provision_generation);
    assert_eq!(
        provider.snapshot(handle).await.unwrap().request.image.uri,
        target
    );
    fixture.finish().await;
}
