use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::workspace_journal_rules::*;

#[test]
fn journal_terminal_contract() {
    assert!(!workspace_removal_barrier_required(b"remove"));
    assert!(workspace_removal_barrier_required(b"prepare"));
    assert!(workspace_removal_barrier_required(b"setup"));
    assert!(workspace_removed_error(b"workspace_removed"));
    assert!(!workspace_removed_error(b"workspace_removed_retry"));
    assert!(workspace_terminal_failure_allowed(false));
    assert!(!workspace_terminal_failure_allowed(true));
    let completion = workspace_terminal_state::<u8, u8>(WorkspaceTerminalUpdate::Completion(7));
    assert_eq!(completion.status, WorkspaceTerminalStatus::Completed);
    assert_eq!(completion.receipt, Some(7));
    assert_eq!(completion.failure, None);
    let failure = workspace_terminal_state::<u8, u8>(WorkspaceTerminalUpdate::Failure(4));
    assert_eq!(failure.status, WorkspaceTerminalStatus::Failed);
    assert_eq!(failure.receipt, None);
    assert_eq!(failure.failure, Some(4));
    let unknown = workspace_terminal_state::<u8, u8>(WorkspaceTerminalUpdate::Indeterminate(3));
    assert_eq!(unknown.status, WorkspaceTerminalStatus::Indeterminate);
    assert_eq!(unknown.receipt, None);
    assert_eq!(unknown.failure, Some(3));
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
