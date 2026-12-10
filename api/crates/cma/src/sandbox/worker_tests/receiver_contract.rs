use super::*;
use crate::agent_manager::takeover::native_home_with_bootstrap;
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::agent_access_fixtures::{sandbox, workspace};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::store::{
    WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceAdmissionStore, WorkspaceStore,
};
use layer2_core::sandbox::{RuntimeBinding, WorkspaceStatus, WorkspaceWorkState};

fn predecessor() -> Sandbox {
    let mut parent = sandbox("epoch-wire");
    let home = native_home_with_bootstrap(&parent.id, "1");
    let image = home
        .retained_native_claim()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "original-runtime".into(),
        runtime_version: image,
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: parent.created_at.clone(),
    });
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent
}

async fn workspace_worker_refusal(removing: bool) {
    let harness = Harness::new(vec![], 0, Duration::ZERO).await;
    let mut parent = predecessor();
    harness.store.create_sandbox(parent.clone()).await.unwrap();
    let mut child = workspace(&parent, "receiver");
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    if removing {
        harness.store.create_workspace(child.clone()).await.unwrap();
        assert_eq!(
            harness
                .store
                .begin_workspace_removal(&child.id, &parent.owner, at.clone())
                .await,
            Err(SandboxStoreError::SandboxReceiverContractMismatch)
        );
        assert_eq!(
            harness.store.get_workspace(&child.id).await.unwrap(),
            Some(child.clone())
        );
        // Reproduce a removal already admitted by the previous AM using a
        // real removal lease, then restore the predecessor image before dispatch.
        let old_home = parent.lifecycle.home.take();
        parent.lifecycle.home = Some(Box::new(native_home_with_bootstrap(&parent.id, "2")));
        parent.revision += 1;
        harness
            .store
            .save_sandbox(parent.revision - 1, parent.clone())
            .await
            .unwrap();
        child = harness
            .store
            .begin_workspace_removal(&child.id, &parent.owner, at.clone())
            .await
            .unwrap();
        parent.lifecycle.home = old_home;
        parent.revision += 1;
        harness
            .store
            .save_sandbox(parent.revision - 1, parent.clone())
            .await
            .unwrap();
    } else {
        child.status = WorkspaceStatus::Preparing;
        child.ready_at = None;
        child.resolved_commit = None;
        child.work = WorkspaceWorkState::new(at.clone());
        let admission = WorkspaceAdmission {
            workspace: child.clone(),
            binding: None,
            kind: WorkspaceAdmissionKind::Manual,
            event_at: at.clone(),
        };
        assert!(matches!(
            harness.store.admit_workspace(admission).await,
            Err(SandboxStoreError::SandboxReceiverContractMismatch)
        ));
        assert!(harness
            .store
            .get_workspace(&child.id)
            .await
            .unwrap()
            .is_none());
        // A predecessor AM could have admitted this row before the rollout.
        harness.store.create_workspace(child.clone()).await.unwrap();
    }
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
        },
        WorkspaceWorkerConfig::new("wire-control", "test").with_replicas(true),
    );
    assert_eq!(
        worker.run_one(&child.id, now).await,
        Err(SandboxStoreError::SandboxReceiverContractMismatch)
    );
    assert_eq!(
        harness
            .store
            .get_workspace(&child.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        child.status
    );
    assert_eq!(
        harness.store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent)
    );
}

#[tokio::test]
async fn bootstrap_one_refuses_workspace_creation_before_inspection() {
    workspace_worker_refusal(false).await;
}

#[tokio::test]
async fn bootstrap_one_refuses_online_workspace_removal_before_inspection() {
    workspace_worker_refusal(true).await;
}

async fn retained_worker_refusal(kind: MajorOpKind) {
    let harness = Harness::new(vec![], 0, Duration::ZERO).await;
    let (client, name, store) = database().await;
    let parent = predecessor();
    store.create_sandbox(parent.clone()).await.unwrap();
    let ctx = OperationContext {
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(None, "receiver-control".into(), kind, "member".into(), 1)
            .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        },
    };
    assert_eq!(
        harness.worker.qualify_retained_receiver(&store, &ctx).await,
        Err(SandboxStoreError::SandboxReceiverContractMismatch)
    );
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn bootstrap_one_refuses_pause_before_runtime_challenge() {
    retained_worker_refusal(MajorOpKind::PauseSandbox).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn bootstrap_one_refuses_revive_before_starting_a_pod() {
    retained_worker_refusal(MajorOpKind::ReviveSandbox).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn bootstrap_one_refuses_image_update_before_starting_a_pod() {
    retained_worker_refusal(MajorOpKind::UpdateSandboxImage).await;
}

#[test]
fn replacement_requires_evidence_for_the_actual_image() {
    let mut parent = predecessor();
    let replacement = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    parent.runtime.as_mut().unwrap().runtime_version = replacement.clone();
    assert_eq!(
        parent.require_sandbox_epoch_receiver(),
        Err(SandboxStoreError::SandboxReceiverContractMismatch)
    );
    parent.lifecycle.confirmed_epoch_receiver_image = Some(replacement);
    assert_eq!(parent.require_sandbox_epoch_receiver(), Ok(()));
    parent.runtime.as_mut().unwrap().runtime_version =
        format!("registry.example/runtime@sha256:{}", "c".repeat(64));
    assert_eq!(
        parent.require_sandbox_epoch_receiver(),
        Err(SandboxStoreError::SandboxReceiverContractMismatch)
    );
}
