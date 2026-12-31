use cma_runtime::workspace_journal_rules::*;

#[test]
fn journal_request_contract() {
    let expected = WorkspaceRequestIdentity { workspace: b"w", operation: b"o", digest: b"d" };
    assert!(workspace_request_identity_matches(expected, expected, b"d"));
    assert!(!workspace_request_identity_matches(expected, expected, b"wrong"));
    assert!(!workspace_request_identity_matches(
        WorkspaceRequestIdentity { workspace: b"different", ..expected },
        expected,
        b"d",
    ));
    assert!(workspace_request_name_allowed(b"app-name"));
    assert!(!workspace_request_name_allowed(b"../app-name"));
    assert!(workspace_prepare_depth_allowed(1));
    assert!(workspace_prepare_depth_allowed(1_000));
    assert!(!workspace_prepare_depth_allowed(0));
    assert!(!workspace_prepare_depth_allowed(1_001));
}

#[test]
fn journal_validation_contract() {
    let WorkspacePrepareCheck::Git { url, reference, allow_local } = workspace_prepare_check(
        WorkspacePrepareSource::Snapshot { url: "snapshot", reference: Some("main") },
        true,
    ) else { panic!("snapshot requires a Git check") };
    assert_eq!((url, reference, allow_local), ("snapshot", Some("main"), false));
    assert!(matches!(
        workspace_prepare_check(
            WorkspacePrepareSource::Clone { url: "/local", reference: None }, true,
        ),
        WorkspacePrepareCheck::Git { allow_local: true, url: "/local", reference: None }
    ));
    assert!(workspace_optional_receipt_allowed(None));
    assert!(!workspace_optional_receipt_allowed(Some(false)));
    assert!(workspace_optional_receipt_allowed(Some(true)));
    assert_eq!(shared_move_component(Some("file")), Ok("file"));
    assert_eq!(shared_move_component::<&str>(None), Err(()));
    assert_eq!(workspace_stored_failure(None, None), WorkspaceFailureDisposition::Missing);
    let failure = || WorkspaceStoredFailure { code: b"terminal", detail: "failed", retryable: false };
    assert_eq!(workspace_stored_failure(Some(failure()), Some(b"terminal")), WorkspaceFailureDisposition::Retain);
    assert_eq!(workspace_stored_failure(Some(failure()), Some(b"another")), WorkspaceFailureDisposition::Invalid);
}
