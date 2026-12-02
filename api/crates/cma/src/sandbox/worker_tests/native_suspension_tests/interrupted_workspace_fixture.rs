use super::*;

pub(super) async fn exercise() {
    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };
    let (f, admitted, workspace, mut now) = admitted().await;
    let active = f.drive(&admitted.id, SandboxStatus::Active, TARGET).await;
    f.provider
        .backend
        .interrupted_workspace
        .store(true, Ordering::SeqCst);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: f.store.clone(),
            adapter: f.adapter(TARGET),
        },
        WorkspaceWorkerConfig::new("workspace-after-recovery", "test"),
    );
    now += Duration::from_secs(6);
    assert!(worker.run_one(&workspace.id, now).await.unwrap());
    let pending = f.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(pending.status, WorkspaceStatus::Preparing);
    assert!(pending.failed.is_none());
    assert_eq!(pending.id, workspace.id);
    assert_eq!(pending.sandbox_id, workspace.sandbox_id);
    assert_eq!(pending.owner, workspace.owner);
    assert_eq!(pending.name, workspace.name);
    assert_eq!(pending.path, workspace.path);
    assert_eq!(pending.source, workspace.source);
    assert!(pending.work.lease.is_none());
    assert!(!pending.work_is_settled());
    assert_eq!(f.stored(&active.id).await.status, SandboxStatus::Active);
    let rows = f
        .database()
        .collection::<mongodb::bson::Document>("workspaces");
    let id = mongodb::bson::doc! {"_id": workspace.id.as_str()};
    let row = rows.find_one(id.clone()).await.unwrap().unwrap();
    assert_eq!(row.get("removed_at"), Some(&mongodb::bson::Bson::Null));
    assert_eq!(row.get_str("name").unwrap(), workspace.name);
    let mut duplicate = workspace.clone();
    duplicate.id = layer2_core::WorkspaceId::generate();
    assert!(matches!(
        f.store.create_workspace(duplicate).await,
        Err(layer2_core::sandbox::store::SandboxStoreError::Duplicate)
    ));
    let admitted_lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(admitted_lease.op_kind, MajorOpKind::CreateWorkspace);
    let first = {
        let requests = f
            .provider
            .backend
            .workspace_initialization_requests
            .lock()
            .unwrap();
        assert_eq!(requests.len(), 1);
        requests[0].clone()
    };
    assert_eq!(first.request.workspace.workspace_id, workspace.id.as_str());
    assert_eq!(first.request.workspace.name, workspace.name);
    assert_eq!(first.authority_fence, admitted_lease.op_fence);
    // Confirmed discard is a separate reply to the same admitted operation.
    f.provider
        .backend
        .discard_workspace
        .store(true, Ordering::SeqCst);
    let expires = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(admitted_lease.lease_until_ms).unwrap() + 1);
    let due = stamp_time(&pending.work.ready_at).max(expires);
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait).await;
    }
    let due = SystemTime::now();
    assert!(worker.run_one(&workspace.id, due).await.unwrap());
    let failed = f.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert!(failed.work_is_settled());
    assert!(failed.work.lease.is_none());
    assert_eq!(
        failed.failed.as_ref().unwrap().class,
        Workspace::INITIALIZATION_DISCARDED_CLASS
    );
    let second = {
        let requests = f
            .provider
            .backend
            .workspace_initialization_requests
            .lock()
            .unwrap();
        assert_eq!(requests.len(), 2);
        requests[1].clone()
    };
    assert_eq!(second.request, first.request);
    assert_eq!(second.provenance, first.provenance);
    assert!(second.authority_fence > first.authority_fence);
    let settled = rows.find_one(id).await.unwrap().unwrap();
    for field in [
        "op_lease",
        "workspace_operation_claim",
        "workspace_effect_target",
    ] {
        assert!(!settled.contains_key(field), "retained {field}");
    }
    assert!(settled.get_str("removed_at").is_ok());
    let discarded: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(
            settled
                .get_document("discarded_initialization_lease")
                .unwrap()
                .clone(),
        )
        .unwrap();
    assert_eq!(discarded.op_id, admitted_lease.op_id);
    assert_eq!(
        discarded.originating_fence(),
        admitted_lease.originating_fence()
    );
    assert_eq!(discarded.op_fence, second.authority_fence);
    assert_eq!(discarded.deadline_at_ms, admitted_lease.deadline_at_ms);
    assert!(!worker
        .run_one(&workspace.id, due + Duration::from_secs(60))
        .await
        .unwrap());
    assert_eq!(
        f.store.get_workspace(&workspace.id).await.unwrap(),
        Some(failed)
    );
    assert_eq!(f.stored(&active.id).await.status, SandboxStatus::Active);
    let calls = f.provider.backend.calls.snapshot();
    assert_eq!(
        calls
            .iter()
            .filter(|call| *call == "workspace-indeterminate")
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| *call == "workspace-discarded")
            .count(),
        1
    );
    assert_eq!(
        f.provider
            .backend
            .workspace_initialization_requests
            .lock()
            .unwrap()
            .len(),
        2
    );
    f.finish().await;
}
