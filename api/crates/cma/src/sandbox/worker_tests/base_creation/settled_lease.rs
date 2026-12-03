//! Owner lifecycle commands admit from the settled lease a provisioned Sandbox retains.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::*;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult, SandboxStoreError,
};
use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};
use mongodb::bson::{doc, Bson, Document};

async fn row(fixture: &FencedNativeFixture, sandbox: &Sandbox) -> Document {
    fixture
        .database()
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap()
}

/// A real Create retains its settled lease at fence one and clears ordinary work.
async fn provisioned(fixture: &FencedNativeFixture) -> Sandbox {
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    let settled = active.operation_lease().expect("Create retains its lease");
    assert_eq!(settled.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(settled.op_fence, 1);
    assert!(active.in_flight_operation().is_none() && active.work.lease.is_none());
    let stored = row(fixture, &active).await;
    let lease = stored.get_document("op_lease").unwrap();
    eprintln!(
        "provisioned Active op_lease={lease} owner_epoch={:?} work_lease_expires_at={:?}",
        stored.get("owner_epoch"),
        stored.get("work_lease_expires_at"),
    );
    assert_eq!(lease.get_str("op_kind").unwrap(), "provision_sandbox");
    assert!(matches!(
        lease.get("op_fence"),
        Some(Bson::Int64(1) | Bson::Int32(1))
    ));
    active
}

fn scheduled(result: SandboxLifecycleCommandResult, status: SandboxStatus) -> Sandbox {
    let SandboxLifecycleCommandResult::Accepted(outcome) = result else {
        panic!("the owner command must be admitted: {result:?}");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, status);
    outcome.sandbox
}

fn successor_of(lease: &ActiveOpLease, previous: &Sandbox, kind: MajorOpKind) {
    let settled = previous.operation_lease().unwrap();
    assert_eq!(lease.op_kind, kind);
    assert_eq!(lease.op_fence, settled.op_fence + 1);
    assert_ne!(lease.op_id, settled.op_id);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_pause_and_revive_admit_after_settled_create_lease() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let active = provisioned(&fixture).await;
    let store = &fixture.store;

    // The public route sends no expected revision.
    let pausing = scheduled(
        store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                active.id.clone(),
                active.owner.clone(),
                layer2_core::now_rfc3339(),
                None,
            ))
            .await
            .unwrap(),
        SandboxStatus::Pausing,
    );
    let pause = pausing.in_flight_operation().unwrap().clone();
    successor_of(&pause, &active, MajorOpKind::PauseSandbox);

    // A command captured before the admission cannot overwrite the live lease.
    assert_eq!(
        store
            .schedule_sandbox_lifecycle(
                SandboxLifecycleCommand::pause(
                    active.id.clone(),
                    active.owner.clone(),
                    layer2_core::now_rfc3339(),
                    None,
                )
                .at_revision(active.revision),
            )
            .await,
        Err(SandboxStoreError::Conflict)
    );
    let live = row(&fixture, &active).await;
    assert_eq!(
        live.get_document("op_lease")
            .unwrap()
            .get_str("op_id")
            .unwrap(),
        pause.op_id
    );

    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, NATIVE_POOL_FIXTURE_IMAGE)
        .await;
    let reviving = scheduled(
        store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                paused.id.clone(),
                paused.owner.clone(),
                layer2_core::now_rfc3339(),
                SandboxReviveCause::ExplicitRequest,
            ))
            .await
            .unwrap(),
        SandboxStatus::Reviving,
    );
    successor_of(
        reviving.in_flight_operation().unwrap(),
        &paused,
        MajorOpKind::ReviveSandbox,
    );
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_runtime_update_admits_after_settled_create_lease() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let active = provisioned(&fixture).await;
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
    let update = rotating.in_flight_operation().unwrap().clone();
    successor_of(&update, &active, MajorOpKind::UpdateSandboxImage);

    // The live update lease rejects a second admission from the settled snapshot.
    let other = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
    let other_release = PinnedReleasedRuntime::new(other.clone(), None).snapshot();
    assert!(store
        .admit_guarded_manual_runtime_update(&active, &other, &other_release)
        .await
        .is_err());
    let live = row(&fixture, &active).await;
    assert_eq!(
        live.get_document("op_lease")
            .unwrap()
            .get_str("op_id")
            .unwrap(),
        update.op_id
    );
    fixture.finish().await;
}
