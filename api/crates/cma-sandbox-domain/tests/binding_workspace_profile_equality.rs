use cma_sandbox_domain::profiles::{
    workspace::same_workspace_profile_snapshot, ProfileRef, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use cma_types::{AgentProfileId, WorkspaceProfileId};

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

#[test]
fn workspace_snapshot_preserves_identity_and_full_content() {
    let original = WorkspaceProfileSnapshot {
        id: WorkspaceProfileId("wsp_original".into()),
        revision: 2,
        digest: "original-digest".into(),
        content: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
            name: "workspace".into(),
            setup_commands: vec!["first".into(), "second".into()],
            agent_profiles: Vec::new(),
        },
    };
    assert!(same_workspace_profile_snapshot(&original, &original));
    let mut changed = original.clone();
    changed.id.0.push_str("-replacement");
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.revision += 1;
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.digest.push_str("-replacement");
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.content.setup_commands.swap(0, 1);
    assert_ne!(original, changed);
}

#[test]
fn workspace_commands_preserve_phase_and_order() {
    let profile = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory {
            name: "workspace".into(),
        },
        name: "workspace".into(),
        setup_commands: [
            "setup first",
            "# cma:after-credentials\ncredential first",
            "setup containing\n# cma:after-credentials\n",
            "# cma:after-credentials\r\nsetup with CRLF",
            "# cma:after-credentials\n",
            "# cma:after-credentials ",
            "# cma:after-credentials\ncredential first",
            "set up café",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        agent_profiles: Vec::new(),
    };
    assert_eq!(
        profile.preparation_commands(),
        [
            "setup first",
            "setup containing\n# cma:after-credentials\n",
            "# cma:after-credentials\r\nsetup with CRLF",
            "# cma:after-credentials ",
            "set up café",
        ]
    );
    assert_eq!(
        profile.credential_commands(),
        [
            "# cma:after-credentials\ncredential first",
            "# cma:after-credentials\n",
            "# cma:after-credentials\ncredential first",
        ]
    );
}
