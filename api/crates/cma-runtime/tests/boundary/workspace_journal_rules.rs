use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::workspace_journal_rules::*;

#[test]
fn journal_terminal_contract() {
    assert!(matches!(workspace_journal_commit::<u8>(Ok(())), WorkspaceJournalCommit::Rename));
    assert!(matches!(
        workspace_journal_commit(Err(3u8)),
        WorkspaceJournalCommit::RemoveAndReport(3),
    ));
}

#[test]
fn journal_publication_contract() {
    assert_eq!(shared_move_recovery(true), SharedMoveRecovery::Publish);
    assert_eq!(shared_move_recovery(false), SharedMoveRecovery::RemoveReceipt);
    assert!(workspace_journal_directory(true, false));
    assert!(!workspace_journal_directory(false, false));
    assert!(!workspace_journal_directory(false, true));
    assert!(matches!(
        workspace_journal_path_parts(Some("workspace"), Some("record")),
        WorkspaceJournalPathParts::Ready("workspace", "record"),
    ));
    assert!(matches!(
        workspace_journal_path_parts::<&str, &str>(None, None),
        WorkspaceJournalPathParts::MissingParent,
    ));
    assert!(matches!(
        workspace_journal_path_parts::<&str, &str>(Some("workspace"), None),
        WorkspaceJournalPathParts::InvalidStem,
    ));
}

#[test]
fn journal_file_contract() {
    let name = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json";
    assert!(canonical_workspace_journal_name(name.as_bytes()));
    assert!(!canonical_workspace_journal_name(
        name.to_uppercase().as_bytes()
    ));
    assert!(!canonical_workspace_journal_name(&name.as_bytes()[1..]));
    assert!(!canonical_workspace_journal_name(&name.as_bytes()[..64]));
    assert_eq!(
        workspace_journal_name(name.as_bytes()),
        Some(WorkspaceJournalFile::Canonical)
    );
    assert_eq!(
        workspace_journal_name(b".workspace-journal-.tmp"),
        Some(WorkspaceJournalFile::Temporary)
    );
    assert_eq!(workspace_journal_name(b".workspace-journal-_.tmp"), None);
    assert_eq!(workspace_journal_name(b".workspace-journal-a/tmp"), None);
    assert_eq!(workspace_journal_name(b"other.json"), None);
    assert!(temporary_workspace_journal_name(
        format!(".workspace-journal-{}.tmp", "Z".repeat(217)).as_bytes()
    ));
    assert!(!temporary_workspace_journal_name(
        format!(".workspace-journal-{}.tmp", "Z".repeat(218)).as_bytes()
    ));
    assert!(workspace_journal_entry_bound(1023));
    assert!(!workspace_journal_entry_bound(1024));
    assert!(workspace_journal_bytes(8_388_608));
    assert!(!workspace_journal_bytes(8_388_609));
    assert!(workspace_journal_file(true, 8_388_608));
    assert!(!workspace_journal_file(true, 8_388_609));
    assert!(!workspace_journal_file(false, 0));
}

#[test]
fn shared_move_contract() {
    let trash = [PathPart::Normal(b".trash"), PathPart::Normal(b"entry")];
    let other = [
        PathPart::Normal(b".trash-other"),
        PathPart::Normal(b"entry"),
    ];
    assert!(!shared_move_source_allowed(&trash));
    assert!(shared_move_source_allowed(&other));
    assert!(workspace_journal_path_matches(&trash, &trash));
    assert!(!workspace_journal_path_matches(&trash, &other));
    assert!(!workspace_journal_path_matches(&trash, &trash[..1]));
    assert!(matches!(
        shared_move_private(1, 1, None),
        SharedMovePrivate::Publish
    ));
    assert!(matches!(
        shared_move_private(1, 2, Some(b"x")),
        SharedMovePrivate::Refuse
    ));
    assert!(matches!(
        shared_move_private(1, 1, Some(b"x")),
        SharedMovePrivate::RequireMarker(b"x")
    ));
    assert!(shared_move_marker_matches(b"workspace", Some(b"workspace")));
    assert!(!shared_move_marker_matches(b"workspace", Some(b"other")));
    assert!(!shared_move_marker_matches(b"workspace", None));
    assert!(shared_move_live_inode(1, 1));
    assert!(!shared_move_live_inode(2, 1));
    assert!(shared_move_live_device(1, 1));
    assert!(!shared_move_live_device(2, 1));
}

#[test]
fn journal_observation_contract() {
    use WorkspaceJournalErrorKind::{NotFound, Other};

    assert_eq!(workspace_observed_entry::<u8, u8>(Ok(17)), Ok(Some(17)));
    assert_eq!(workspace_observed_entry::<u8, u8>(Err((NotFound, 2))), Ok(None));
    assert_eq!(workspace_observed_entry::<u8, u8>(Err((Other, 31))), Err(31));
    assert!(workspace_observed_absence::<u8, u8>(Ok(None)));
    assert!(!workspace_observed_absence::<u8, u8>(Err(31)));
    assert!(!workspace_observed_absence::<u8, u8>(Ok(Some(17))));
    assert!(shared_move_uses_artifact_name::<&str>(None));
    assert!(!shared_move_uses_artifact_name(Some("workspace")));
}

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
