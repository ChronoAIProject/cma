use cma_sandbox_domain::profiles::{ProfileRef, WorkspaceLocation, WorkspaceProfileContent};
use cma_types::AgentProfileId;

#[test]
fn workspace_location_preserves_the_public_operation() {
    let original = WorkspaceLocation::PublicRepositorySnapshot {
        url: "https://github.com/example/project".into(),
        commit: "0000000000000000000000000000000000000000".into(),
        operation_id: "op-original".into(),
    };
    let replacement = WorkspaceLocation::PublicRepositorySnapshot {
        url: "https://github.com/example/project".into(),
        commit: "0000000000000000000000000000000000000000".into(),
        operation_id: "op-replacement".into(),
    };
    assert_eq!(original, original.clone());
    assert_ne!(original, replacement);
}

#[test]
fn workspace_location_preserves_an_explicit_reference() {
    let absent = WorkspaceLocation::RepositorySnapshot {
        url: "https://github.com/example/project".into(),
        reference: None,
        connection_id: None,
    };
    let explicit = WorkspaceLocation::RepositorySnapshot {
        url: "https://github.com/example/project".into(),
        reference: Some(String::new()),
        connection_id: None,
    };
    let repository = WorkspaceLocation::GitRepository {
        url: "https://github.com/example/project".into(),
        reference: None,
    };

    assert_eq!(absent, absent.clone());
    assert_ne!(absent, explicit);
    assert_ne!(absent, repository);
}

#[test]
fn workspace_profile_preserves_order_and_reference_revision() {
    let base = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory {
            name: "workspace".to_owned(),
        },
        name: "workspace".to_owned(),
        setup_commands: vec!["first".to_owned(), "second".to_owned()],
        agent_profiles: vec![
            ProfileRef::new(AgentProfileId("agp_first".to_owned()), 1),
            ProfileRef::new(AgentProfileId("agp_second".to_owned()), 2),
        ],
    };
    assert_eq!(base, base.clone());
    let mut changed = base.clone();
    changed.setup_commands.swap(0, 1);
    assert_ne!(base, changed);
    let mut changed = base.clone();
    changed.agent_profiles.swap(0, 1);
    assert_ne!(base, changed);
    let mut changed = base.clone();
    changed.agent_profiles[0].revision = 3;
    assert_ne!(base, changed);
}
