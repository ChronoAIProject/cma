use cma_sandbox_domain::profiles::WorkspaceLocation;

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
