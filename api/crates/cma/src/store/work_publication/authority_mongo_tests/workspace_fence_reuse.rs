use super::*;
use crate::store::sandbox_mongo_integration_tests::provisioning_sandbox;
use layer2_core::profiles::WorkspaceProfileRef;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};
use layer2_core::sandbox::SandboxOrigin;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn workspace_transaction_reuse_refuses_changed_bootstrap_input() {
    let f = Fixture::new().await;
    let mut parent = provisioning_sandbox("sbx_workspace_bootstrap_reuse");
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "workspace-fence-reuse-fixture".into(),
    };
    let original = workspace(&parent);
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        original.profile.id.clone(),
        original.profile.revision,
    )];
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    let name = SandboxAdmissionName::Exact(parent.name.clone());
    let admission = SandboxAdmission::new(parent, name, 1, now()).unwrap();
    let parent = admission.sandbox;
    f.independent
        .sandboxes
        .insert_one(
            crate::store::sandboxes::admitted_sandbox_document(
                &parent,
                0,
                &admission.name,
                &admission.admission_fingerprint,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    f.independent
        .create_workspace(original.clone())
        .await
        .unwrap();
    let claimed = f
        .independent
        .claim_workspace_work(&original.id, "worker", now(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
    let mut deferred = claimed.clone();
    deferred.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    assert!(!parent.defers_lifecycle_workspace(&claimed));
    assert!(parent.defers_lifecycle_workspace(&deferred));
    let store = f.store.clone().with_workspace_renewal_fence_reuse(true);
    assert_initial_refusal(&store, &parent, &claimed, &deferred).await;
    assert_eq!(
        f.independent.get_workspace(&claimed.id).await.unwrap(),
        Some(claimed)
    );
    f.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn workspace_transaction_reuse_rejects_stale_owner_after_takeover() {
    let f = Fixture::new().await;
    let parent = sandbox("sbx_workspace_stale_reuse");
    let original = workspace(&parent);
    f.independent.create_sandbox(parent.clone()).await.unwrap();
    f.independent
        .create_workspace(original.clone())
        .await
        .unwrap();
    let stale = f
        .independent
        .claim_workspace_work(&original.id, "predecessor", now(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
    f.independent
        .workspaces
        .update_one(
            doc! {"_id": original.id.as_str()},
            doc! {"$set": {"work_lease_expires_at":MINUTE, "record.work.lease.expires_at":MINUTE}},
        )
        .await
        .unwrap();
    let successor = f
        .independent
        .claim_workspace_work(&original.id, "successor", now(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor.work.lease.as_ref().unwrap().fence, 2);
    for enabled in [false, true] {
        let store = f.store.clone().with_workspace_renewal_fence_reuse(enabled);
        assert_initial_refusal(&store, &parent, &stale, &stale).await;
    }
    assert_eq!(
        f.independent.get_workspace(&original.id).await.unwrap(),
        Some(successor)
    );
    f.drop_database().await;
}

async fn assert_initial_refusal(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    claimed: &Workspace,
    renewal: &Workspace,
) {
    let authority = WorkAuthority::new(
        ClaimedWork::Workspace(Box::new(claimed.clone())),
        Instant::now(),
    )
    .with_parent(parent.clone())
    .unwrap();
    let result = crate::store::work_publication::scope(
        store,
        authority.run(
            async { panic!("refused Workspace must never dispatch") },
            || async {
                store
                    .renew_workspace_authority(renewal, &now(), &work_lease_deadline())
                    .await
            },
        ),
    )
    .await;
    assert_eq!(result, Err::<(), _>(SandboxStoreError::Conflict));
}
