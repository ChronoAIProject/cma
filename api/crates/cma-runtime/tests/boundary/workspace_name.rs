use cma_runtime::workspace_name::{workspace_rendered_identity_allowed, workspace_versioned_name};

#[test]
fn workspace_names_have_the_exact_prefix_separators_and_suffix() {
    assert_eq!(
        workspace_versioned_name("ws_1", "setup"),
        "workspace:ws_1:setup:v1"
    );
    assert_eq!(
        workspace_versioned_name("ws_1", "credential-setup"),
        "workspace:ws_1:credential-setup:v1"
    );
    for wrong in [
        b"workspace:ws_2:setup:v1".as_slice(),
        b"workspace:ws_1:setup:v2",
        b"workspace:ws_1:setup",
        b"workspace:ws_1:setup:v1:more",
    ] {
        assert!(!workspace_rendered_identity_allowed(
            "ws_1",
            "setup",
            wrong,
            &[b'a'; 64]
        ));
    }
}

#[test]
fn workspace_identity_checks_both_original_renderings() {
    let workspace = "ws_1";
    let digest = [b'a'; 64];
    assert!(workspace_rendered_identity_allowed(
        workspace,
        "setup",
        b"workspace:ws_1:setup:v1",
        &digest
    ));
    assert!(workspace_rendered_identity_allowed(
        workspace,
        "setup",
        b"workspace:ws_1:credential-setup:v1",
        &digest
    ));
    assert!(!workspace_rendered_identity_allowed(
        workspace,
        "setup",
        b"workspace:other:credential-setup:v1",
        &digest
    ));
    assert!(!workspace_rendered_identity_allowed(
        workspace,
        "prepare",
        b"workspace:ws_1:credential-setup:v1",
        &digest
    ));
}
