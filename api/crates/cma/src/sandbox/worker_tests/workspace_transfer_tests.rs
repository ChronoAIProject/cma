//! The production transfer/publication seam; Mongo separately proves owner-only proof selection.
use super::*;
use crate::sandbox::credential::ManagedSandboxCredentials;
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::native_prepared::NativePreparedWorkspaceProof;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    WorkspacePreparationCompletion, WorkspaceStore, WorkspaceWorkerStore,
};
use layer2_core::sandbox::{Workspace, WorkspaceOrigin, WorkspaceStatus, WorkspaceWorkState};
use layer3_adapter::hosted::HostedMutation;

#[path = "workspace_transfer_tests/mongo_publication.rs"]
mod mongo_publication;

async fn owned(
    harness: &Harness,
    supplied_credential: Option<&ProvidedCredential>,
) -> (
    Arc<Pools>,
    Sandbox,
    Workspace,
    WorkspacePreparationCompletion,
    SystemTime,
) {
    let pools = pools(harness, &[]);
    let receiver = adapter(harness, pools.clone());
    let mut prepared = reservation(harness).await;
    let policy = layer3_adapter::HomeVolumePolicy {
        mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
        template_name: String::new(),
        template_generation: String::new(),
        ..home_tests::home_policy()
    };
    let mut proof: Option<NativePreparedWorkspaceProof> = None;
    for _ in 0..20 {
        (prepared, proof) = crate::sandbox::native_prepared::prepare_step_with_proof(
            receiver.as_ref(),
            "test",
            &prepared,
            &policy,
            proof,
        )
        .await
        .unwrap();
        prepared = persist(harness, prepared).await;
        if prepared.state == WarmSandboxState::Ready {
            break;
        }
    }
    let proof = proof.unwrap();
    let mut parent = harness.stored(&prepared.id).await;
    let previous = parent.revision;
    parent.profile = prepared.plan.profile.clone();
    parent.runtime = prepared.runtime.clone();
    parent.lifecycle.home = prepared.home.clone();
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.work.execution = Some(prepared.plan.execution);
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    let now = start_time(&parent) + Duration::from_secs(1);
    let binding = parent.runtime.as_ref().unwrap();
    let runtime = RuntimeHandle::new(&binding.runtime_id);
    let lease = ActiveOpLease::successor(
        None,
        format!("transfer:{}", parent.id),
        MajorOpKind::ClaimPreparedSandbox,
        "owner".into(),
        i64::try_from(
            now.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap(),
    )
    .unwrap();
    let ctx = OperationContext {
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: binding.provision_generation.unwrap(),
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: layer2_core::DeterministicKeyTree::runtime_allocation_name(
                parent.id.as_str(),
            ),
            claim: None,
            controller: None,
        },
    };
    prepared.state = WarmSandboxState::Claimed;
    parent.work.prepared_installation_digest = prepared.installed_request_sha256.clone();
    let material = if let Some(credential) = supplied_credential {
        ManagedSandboxCredentials::provided_material(
            &parent.id,
            &parent.owner,
            &parent.credential.effective_reaches(),
            credential,
        )
        .unwrap()
    } else {
        harness.credentials.issue(&parent, 1, now).await.unwrap()
    };
    let request = crate::sandbox::native_prepared::prepared_create_request(
        &parent,
        &prepared,
        &ctx,
        CredentialPlan {
            value: layer3_adapter::RuntimeCredential::new(material.value.expose()),
            custody_generation: Some(material.authority.generation),
            github_route: material.github_route,
        },
    )
    .unwrap();
    let response = receiver
        .prepare_agent_resources(&runtime, &request)
        .await
        .unwrap();
    crate::sandbox::native_prepared::verify_prepared_create_receipt(
        &request,
        &response,
        &crate::sandbox::native_prepared::prepared_worktree_branch(parent.id.as_str()),
    )
    .unwrap();
    parent.credential.source = material.source;
    parent.credential.key_generation = material.authority.generation;
    parent.credential.current = Some(material.authority);
    parent.credential.delivered = true;
    parent.hydrate_operation_lease(Some(ctx.lease));
    parent.revision += 1;
    // The supplied variant starts durable custody in its Mongo fixture.
    if supplied_credential.is_none() {
        harness
            .store
            .save_sandbox(previous, parent.clone())
            .await
            .unwrap();
        parent = harness.stored(&parent.id).await;
    }
    assert!(parent.credential.delivered);
    let mut workspace = crate::store::agent_access_fixtures::workspace(&parent, "transfer");
    workspace.id = prepared.workspaces[0].id.clone();
    workspace.profile = prepared.plan.workspaces[0].profile.clone();
    workspace.origin = WorkspaceOrigin::Manual;
    workspace.name = "workspace".into();
    workspace.path = "/home/cma/workspace".into();
    workspace.source = layer2_core::sandbox::WorkspaceSource::Empty;
    workspace.status = WorkspaceStatus::Preparing;
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace.work = WorkspaceWorkState::new(rfc3339_at(now));
    workspace.work.execution = Some(prepared.plan.execution);
    harness
        .store
        .create_workspace(workspace.clone())
        .await
        .unwrap();
    (
        pools,
        parent,
        workspace,
        WorkspacePreparationCompletion {
            prepare: proof.prepare,
            setup: proof.setup.unwrap(),
        },
        now,
    )
}

async fn claim(
    harness: &Harness,
    workspace: &Workspace,
    holder: &str,
    now: SystemTime,
) -> Workspace {
    harness
        .store
        .claim_workspace_work(
            &workspace.id,
            holder,
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap()
}

fn worker(harness: &Harness, pools: Arc<Pools>, holder: &str) -> Arc<WorkspaceWorker> {
    WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: adapter(harness, pools),
        },
        WorkspaceWorkerConfig::new(holder, "test"),
    )
}

#[tokio::test]
async fn workspace_transfer_publishes_once_after_one_inspection_without_replays() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, parent, workspace, completed, now) = owned(&harness, None).await;
    let claimed = claim(&harness, &workspace, "transfer", now).await;
    let before = harness.backend.requests().await.len();
    harness.backend.record_workspace_recovery_requests();
    worker(&harness, pools.clone(), "transfer")
        .complete_prepared(&claimed, &parent, completed.clone(), now)
        .await
        .unwrap();
    let ready = harness
        .store
        .get_workspace(&workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(
        ready.resolved_commit.as_deref(),
        Some(completed.prepare.resolved_commit.as_str())
    );
    assert!(ready.work_is_settled());
    assert!(ready.work.lease.is_none());
    let requests = harness.backend.requests().await;
    assert_eq!(
        requests[before..]
            .iter()
            .filter(|(_, r)| matches!(r, RequestFrame::RuntimeStatus(_)))
            .count(),
        1
    );
    assert!(!harness
        .backend
        .workspace_recovery_requests()
        .iter()
        .any(|(_, request)| matches!(request, HostedMutation::InitializeWorkspace(_))));
    // A process restart sees the persisted terminal work state and does no further work.
    let restarted = worker(&harness, pools, "restarted");
    assert!(!restarted.run_one(&workspace.id, now).await.unwrap());
    let events = harness
        .store
        .sandbox_events(&parent.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::WorkspaceReady { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn workspace_transfer_refuses_replaced_runtime_and_stale_workspace_lease() {
    for replace_runtime in [false, true] {
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let (pools, parent, workspace, completed, now) = owned(&harness, None).await;
        let claimed = claim(&harness, &workspace, "stale", now).await;
        if replace_runtime {
            harness
                .backend
                .restart_persistent_process(&RuntimeHandle::new(
                    &parent.runtime.as_ref().unwrap().runtime_id,
                ))
                .await
                .unwrap();
        } else {
            claim(
                &harness,
                &workspace,
                "successor",
                now + Duration::from_secs(60),
            )
            .await;
        }
        let result = worker(&harness, pools, "stale")
            .complete_prepared(&claimed, &parent, completed, now)
            .await;
        if !replace_runtime {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
        }
        assert_ne!(
            harness
                .store
                .get_workspace(&workspace.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorkspaceStatus::Ready
        );
    }
}
