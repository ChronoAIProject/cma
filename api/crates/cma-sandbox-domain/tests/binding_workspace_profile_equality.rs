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

#[test]
fn public_snapshot_and_repository_refusal_precedence() {
    let github = "https://github.com/example/project";
    let commit = "a0".repeat(20);
    let snapshot = |url: &str, operation: &str, revision: &str| {
        WorkspaceLocation::PublicRepositorySnapshot {
            url: url.into(),
            operation_id: operation.into(),
            commit: revision.into(),
        }
        .validate()
    };
    assert!(snapshot(github, "public_Pull-1", &commit).is_ok());
    assert!(snapshot(github, &"a".repeat(128), &commit).is_ok());

    for operation in ["", "op/1", "révision", &"a".repeat(129)] {
        let error = snapshot("bad", operation, "bad").unwrap_err();
        assert_eq!(error.code, "invalid_repository_operation");
        assert_eq!(error.field, "location.operation_id");
    }
    for revision in ["", &"A".repeat(40), &"0".repeat(39), &"g".repeat(40)] {
        let error = snapshot("bad", "op_1", revision).unwrap_err();
        assert_eq!(error.code, "invalid_repository_reference");
        assert_eq!(error.field, "location.reference");
    }
    let error = snapshot("https://GITHUB.COM/example/project", "op_1", &commit).unwrap_err();
    assert_eq!(error.code, "invalid_repository");
    assert_eq!(error.field, "location.url");

    let repository = |url: &str, reference: Option<&str>| {
        WorkspaceLocation::RepositorySnapshot {
            url: url.into(),
            reference: reference.map(str::to_owned),
            connection_id: None,
        }
        .validate()
    };
    assert!(repository(github, None).is_ok());
    assert!(repository(github, Some("refs/heads/café")).is_ok());
    assert!(repository(github, Some(&"a".repeat(255))).is_ok());
    for reference in [
        "",
        "-name",
        "has space",
        "em\u{2003}space",
        "delete\u{7f}",
        &"a".repeat(256),
    ] {
        assert_eq!(
            repository(github, Some(reference)).unwrap_err().code,
            "invalid_repository_reference",
        );
    }
    for url in [
        "https://github.com:443/example/project",
        "https://username@github.com/example/project",
        "https://GITHUB.COM/example/project",
        "https://github.com.example/example/project",
        "https://github.com/example",
    ] {
        assert_eq!(
            repository(url, Some("-name")).unwrap_err().code,
            "invalid_repository",
        );
    }
}

#[test]
fn workspace_repository_paths_count_only_nonempty_segments() {
    let validate = |path: &str| {
        WorkspaceLocation::GitRepository {
            url: format!("https://github.com{path}"),
            reference: None,
        }
        .validate()
    };

    for path in ["/a/b", "//a//b/", "/a%2Fb/c", "/a/extra/../b"] {
        assert!(validate(path).is_ok(), "{path}");
    }
    for path in ["", "/", "/a", "/a/b/c", "/a//b//c/"] {
        let refusal = validate(path).unwrap_err();
        assert_eq!(refusal.code, "invalid_repository", "{path}");
        assert_eq!(refusal.field, "location.url");
    }
}
