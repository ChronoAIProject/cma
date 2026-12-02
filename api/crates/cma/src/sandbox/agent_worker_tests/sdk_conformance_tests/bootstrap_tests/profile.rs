use super::*;
use layer2_core::profiles::{ProfileVisibility, WorkspaceProfile};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::DeterministicKeyTree;

pub(super) fn initial_workspace_id(sandbox: &SandboxId) -> WorkspaceId {
    let keys = DeterministicKeyTree::new(sandbox.as_str(), create_operation_id(sandbox), 1);
    cold_workspace_id(keys)
}

pub(super) fn cold_workspace_id(keys: DeterministicKeyTree) -> WorkspaceId {
    let key = keys.supervisor_operation_key("default-workspace");
    WorkspaceId(format!("wks_{key}"))
}

fn create_operation_id(sandbox: &SandboxId) -> String {
    format!("create:{sandbox}")
}

pub(super) fn seed_memory_create_lease(parent: &mut Sandbox, now: SystemTime) {
    let admitted_at_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    // Mongo admission mints its own lease. The memory store admits the fixture lease.
    let lease = ActiveOpLease::successor(
        None,
        create_operation_id(&parent.id),
        MajorOpKind::ProvisionSandbox,
        "bootstrap-fixture".into(),
        admitted_at_ms,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease));
}

pub(super) async fn publish_workspace_profile(
    profiles: &dyn WorkspaceProfileStore,
    workspace: &Workspace,
    at: &str,
) -> WorkspaceProfileSnapshot {
    let id = &workspace.profile.id;
    profiles
        .create_workspace_profile(WorkspaceProfile {
            internal: false,
            id: id.clone(),
            owner: workspace.owner.clone(),
            name: "Bootstrap Workspace".into(),
            description: String::new(),
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: workspace.profile.content.clone(),
            draft_version: 1,
            created_at: at.into(),
            updated_at: at.into(),
            retired_at: None,
        })
        .await
        .unwrap();
    let revision = profiles
        .publish_workspace_profile(id, 1, at.into())
        .await
        .unwrap();
    WorkspaceProfileSnapshot::from(&revision)
}
