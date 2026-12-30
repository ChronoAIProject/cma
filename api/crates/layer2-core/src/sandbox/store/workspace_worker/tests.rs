use super::super::{InMemorySandboxStore, SandboxStore, WorkspaceAdmissionStore, WorkspaceStore};
use super::*;
use crate::profiles::{
    WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileSnapshot,
};
use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
use crate::sandbox::{SandboxHome, WorkspaceSource, WorkspaceWorkState};
use crate::WorkspaceProfileId;
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

pub(crate) fn workspace(parent: &Sandbox, profile: WorkspaceProfileRef) -> Workspace {
    Workspace {
        id: WorkspaceId("wks_provisioning".into()),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::SandboxProfile { index: 0 },
        profile: WorkspaceProfileSnapshot {
            id: profile.id,
            revision: profile.revision,
            digest: "a".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: Vec::new(),
                agent_profiles: Vec::new(),
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub(crate) fn bind_home(parent: &mut Sandbox) {
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-reference".into(),
        storage_generation: "fixture-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 1;
}

#[test]
fn provisioning_profile_workspace_requires_its_declared_slot_and_bound_runtime() {
    let mut parent = sandbox();
    parent.status = SandboxStatus::Provisioning;
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "create-fixture".into(),
    };
    let profile = WorkspaceProfileRef {
        id: WorkspaceProfileId("wkp_provisioning".into()),
        revision: 1,
    };
    parent
        .profile
        .content
        .workspace_profiles
        .push(profile.clone());
    let mut workspace = workspace(&parent, profile);
    assert!(!workspace.profile_bootstrap_is_ready(&parent));
    bind_home(&mut parent);
    let binding = parent.runtime.as_mut().unwrap();
    binding.provision_generation = Some(1);
    binding.boot_id = Some("b".repeat(32));
    assert!(!workspace.profile_bootstrap_is_ready(&parent));
    let provision = ActiveOpLease::successor(
        None,
        format!("create:{}", parent.id),
        MajorOpKind::ProvisionSandbox,
        "workspace-bootstrap-fixture".into(),
        0,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(provision));
    assert!(workspace.profile_bootstrap_is_ready(&parent));
    let mut settled = workspace.clone();
    settled.status = WorkspaceStatus::Ready;
    settled.ready_at = Some(NOW.into());
    assert!(settled.profile_bootstrap_runtime_matches(&parent));
    assert!(!settled.profile_bootstrap_is_ready(&parent));
    assert!(WorkspaceEffectTarget::from_parent(&settled, &parent).is_err());
    let mut ordinary = parent.clone();
    ordinary.origin = SandboxOrigin::Manual;
    assert!(workspace.profile_bootstrap_is_ready(&ordinary));
    ordinary.credential.delivered = false;
    assert!(!workspace.profile_bootstrap_is_ready(&ordinary));
    parent.credential.delivered = false;
    assert!(!workspace.profile_bootstrap_is_ready(&parent));
    assert!(!settled.profile_bootstrap_runtime_matches(&parent));
    parent.credential.delivered = true;
    parent.lifecycle.runtime_generation_high_water = 2;
    assert!(!workspace.profile_bootstrap_is_ready(&parent));
    assert!(!settled.profile_bootstrap_runtime_matches(&parent));
    parent.lifecycle.runtime_generation_high_water = 1;
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    assert!(!workspace.profile_bootstrap_is_ready(&parent));
    workspace.origin = WorkspaceOrigin::Manual;
    assert!(!workspace.profile_bootstrap_is_ready(&parent));
}

#[tokio::test]
async fn paused_workspace_removal_records_one_incarnation() {
    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    bind_home(&mut parent);
    let binding = parent.runtime.as_mut().unwrap();
    binding.provision_generation = Some(1);
    binding.boot_id = Some("b".repeat(32));
    let pause = ActiveOpLease::successor(
        None,
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-worker".into(),
        i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap() * 1_000).unwrap(),
    )
    .unwrap();
    parent.begin_pause(NOW.into(), None, pause.clone()).unwrap();
    parent
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, NOW.into())
        .unwrap();
    assert_eq!(parent.workspace_offline_pause_fence(), Some(pause.op_fence));
    parent.revision = 1;
    let original = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_offline".into()),
            revision: 1,
        },
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(original.clone()).await.unwrap();
    let removed = store
        .begin_workspace_removal(&original.id, &original.owner, NOW.into())
        .await
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(
        store
            .begin_workspace_removal(&original.id, &original.owner, NOW.into())
            .await
            .unwrap(),
        removed
    );
    assert_eq!(
        store.pending_workspace_removal_paths(&parent).unwrap(),
        vec![(original.id.to_string(), original.path)]
    );
}

#[test]
fn workspace_publication_identity_borrows_the_claimed_fields() {
    use cma_operation_runner::workspace::publication::WorkspacePublicationIdentity;
    let mut claimed = crate::sandbox::command_test_support::workspace(
        "identity-child",
        "identity-parent",
        "identity-owner",
    );
    claimed.name = "identity-name".into();
    claimed.path = "/home/cma/identity-path".into();
    claimed.revision = 17;
    assert_eq!(
        claimed.publication_identity(),
        WorkspacePublicationIdentity {
            workspace_id: "identity-child",
            sandbox_id: "identity-parent",
            owner: "identity-owner",
            name: "identity-name",
            path: "/home/cma/identity-path",
            revision: 17,
        },
    );
}
