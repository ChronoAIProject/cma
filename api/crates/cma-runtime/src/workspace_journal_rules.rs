//! Admission and source custody rules for the Workspace journal.

use crate::enforcement::{bytes_at, exact_bytes};
use crate::filesystem_rules::{path_components_equal, PathPart};

#[cfg(verus_keep_ghost)]
include!("workspace_journal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_JOURNAL_BYTES: u64 = 8 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceJournalFile {
    Canonical,
    Temporary,
}

/// The canonical filename consists of the lowercase digest and the literal JSON suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_workspace_journal_name_rule(name@, result)))]
pub fn canonical_workspace_journal_name(name: &[u8]) -> bool {
    if name.len() != 69 || !bytes_at(name, b".json", 64) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 64, name@.len() == 69, matches_at(name@, b".json"@, 64),
            forall|i: int| 0 <= i < index ==> workspace_journal_lower_hex(#[trigger] name@[i]),
        decreases 64 - index,
    ))]
    while index < 64 {
        if !matches!(name[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// A temporary name uses the journal namespace and limits the length and ASCII spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures temporary_workspace_journal_name_rule(name@, result)))]
pub fn temporary_workspace_journal_name(name: &[u8]) -> bool {
    if name.len() > 240
        || name.len() < 4
        || !bytes_at(name, b".workspace-journal-", 0)
        || !bytes_at(name, b".tmp", name.len() - 4)
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= name@.len() <= 240,
            matches_at(name@, b".workspace-journal-"@, 0),
            matches_at(name@, b".tmp"@, name@.len() - 4),
            forall|i: int| 0 <= i < index ==> workspace_journal_name_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if !matches!(name[index], b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'.' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

/// Any name outside the canonical and temporary namespaces invalidates the inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_name_rule(name@, result)))]
pub fn workspace_journal_name(name: &[u8]) -> Option<WorkspaceJournalFile> {
    if canonical_workspace_journal_name(name) {
        Some(WorkspaceJournalFile::Canonical)
    } else if temporary_workspace_journal_name(name) {
        Some(WorkspaceJournalFile::Temporary)
    } else {
        None
    }
}

/// The directory scan refuses its 1025th entry before checking that entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_entry_bound_rule(index, result)))]
pub fn workspace_journal_entry_bound(index: usize) -> bool {
    index != 1024
}

/// Check the encoded and read-back byte size, including growth after open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_bytes_rule(size, result)))]
pub fn workspace_journal_bytes(size: u64) -> bool {
    size <= MAX_JOURNAL_BYTES
}

/// A journal entry must be a regular file within the retained format limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_file_rule(regular, size, result)))]
pub fn workspace_journal_file(regular: bool, size: u64) -> bool {
    regular && size <= MAX_JOURNAL_BYTES
}

/// Bind a recovery effect to all components of its observed path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_path_rule(observed@, expected@, result)))]
pub fn workspace_journal_path_matches(
    observed: &[PathPart<'_>],
    expected: &[PathPart<'_>],
) -> bool {
    observed.len() == expected.len()
        && path_components_equal(observed, 0, expected, 0, observed.len())
}

/// A recorded shared move cannot name the trash directory as its source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_source_rule(relative@, result)))]
pub fn shared_move_source_allowed(relative: &[PathPart<'_>]) -> bool {
    if relative.is_empty() {
        return true;
    }
    match relative[0] {
        PathPart::Normal(name) => !exact_bytes(name, b".trash"),
        _ => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedMoveRecovery {
    Publish,
    RemoveReceipt,
}

/// Reapply publication for an observed private entry, or remove an orphaned receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_recovery_rule(private_present, result)))]
pub fn shared_move_recovery(private_present: bool) -> SharedMoveRecovery {
    if private_present {
        SharedMoveRecovery::Publish
    } else {
        SharedMoveRecovery::RemoveReceipt
    }
}

/// Scan and publication require an observed directory entry and refuse symlinks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_directory_rule(directory, symlink, result)))]
pub fn workspace_journal_directory(directory: bool, symlink: bool) -> bool {
    directory && !symlink
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceJournalPathParts<P, N> {
    MissingParent,
    InvalidStem,
    Ready(P, N),
}

/// Check the observed parent before accepting the UTF-8 filename stem.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_path_parts_rule(parent, name, result)))]
pub fn workspace_journal_path_parts<P, N>(
    parent: Option<P>,
    name: Option<N>,
) -> WorkspaceJournalPathParts<P, N> {
    match (parent, name) {
        (None, _) => WorkspaceJournalPathParts::MissingParent,
        (Some(_), None) => WorkspaceJournalPathParts::InvalidStem,
        (Some(parent), Some(name)) => WorkspaceJournalPathParts::Ready(parent, name),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SharedMovePrivate<'a> {
    Refuse,
    Publish,
    RequireMarker(&'a [u8]),
}

/// Require the recorded inode before publishing a shared move or reading its workspace marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_private_rule(retained, observed, workspace, result)))]
pub fn shared_move_private(
    retained: u64,
    observed: u64,
    workspace: Option<&[u8]>,
) -> SharedMovePrivate<'_> {
    if retained != observed {
        return SharedMovePrivate::Refuse;
    }
    match workspace {
        Some(workspace) => SharedMovePrivate::RequireMarker(workspace),
        None => SharedMovePrivate::Publish,
    }
}

/// A workspace-marked move requires the exact marker for the recorded Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_marker_rule(expected@, observed, result)))]
pub fn shared_move_marker_matches(expected: &[u8], observed: Option<&[u8]>) -> bool {
    match observed {
        Some(marked) => exact_bytes(expected, marked),
        None => false,
    }
}

/// Observe a live source on the home device only when its inode still matches the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_live_inode_rule(observed, retained, result)))]
pub fn shared_move_live_inode(observed: u64, retained: u64) -> bool {
    observed == retained
}

/// An unchanged source in the current home must be retained on its original path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_live_device_rule(observed, home, result)))]
pub fn shared_move_live_device(observed: u64, home: u64) -> bool {
    observed == home
}

/// Existing removal operations may run while the Workspace removal barrier is held.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_removal_barrier_rule(kind@, result)))]
pub fn workspace_removal_barrier_required(kind: &[u8]) -> bool {
    !exact_bytes(kind, b"remove")
}

/// Only a removal refusal is persisted as a failed pending operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_removed_error_rule(code@, result)))]
pub fn workspace_removed_error(code: &[u8]) -> bool {
    exact_bytes(code, b"workspace_removed")
}

/// A retryable failure cannot settle a Workspace operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_terminal_failure_rule(retryable, result)))]
pub fn workspace_terminal_failure_allowed(retryable: bool) -> bool {
    !retryable
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceTerminalUpdate<R, F> {
    Completion(R),
    Failure(F),
    Indeterminate(F),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTerminalStatus {
    Completed,
    Failed,
    Indeterminate,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceTerminalState<R, F> {
    pub status: WorkspaceTerminalStatus,
    pub receipt: Option<R>,
    pub failure: Option<F>,
}

/// Set the terminal tag and retain only the evidence for that outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_terminal_state_rule(update, result)))]
pub fn workspace_terminal_state<R, F>(update: WorkspaceTerminalUpdate<R, F>) -> WorkspaceTerminalState<R, F> {
    match update {
        WorkspaceTerminalUpdate::Completion(receipt) => WorkspaceTerminalState {
            status: WorkspaceTerminalStatus::Completed,
            receipt: Some(receipt),
            failure: None,
        },
        WorkspaceTerminalUpdate::Failure(failure) => WorkspaceTerminalState {
            status: WorkspaceTerminalStatus::Failed,
            receipt: None,
            failure: Some(failure),
        },
        WorkspaceTerminalUpdate::Indeterminate(failure) => WorkspaceTerminalState {
            status: WorkspaceTerminalStatus::Indeterminate,
            receipt: None,
            failure: Some(failure),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceJournalCommit<E> {
    Rename,
    RemoveAndReport(E),
}

/// Publication renames a durably written temporary record or removes the failed temporary file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_journal_commit_rule(write, result)))]
pub fn workspace_journal_commit<E>(write: Result<(), E>) -> WorkspaceJournalCommit<E> {
    match write {
        Ok(()) => WorkspaceJournalCommit::Rename,
        Err(error) => WorkspaceJournalCommit::RemoveAndReport(error),
    }
}

use crate::admission::JournalStatus;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceReplayHeader<'a> {
    pub version: u32,
    pub sandbox: &'a [u8],
    pub workspace: &'a [u8],
    pub operation: &'a [u8],
    pub digest: &'a [u8],
    pub kind: &'a [u8],
}

/// The replacement must carry the same complete journal operation header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_replay_header_rule(observed, expected, result)))]
pub fn workspace_replay_header_matches(observed: WorkspaceReplayHeader<'_>, expected: WorkspaceReplayHeader<'_>) -> bool {
    observed.version == expected.version
        && exact_bytes(observed.sandbox, expected.sandbox)
        && exact_bytes(observed.workspace, expected.workspace)
        && exact_bytes(observed.operation, expected.operation)
        && exact_bytes(observed.digest, expected.digest)
        && exact_bytes(observed.kind, expected.kind)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceReplayPublication {
    Promote,
    CompareTerminal,
}

/// A published terminal outcome requires comparison with the replacement before cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_replay_publication_rule(status, result)))]
pub fn workspace_replay_publication(status: JournalStatus) -> WorkspaceReplayPublication {
    if matches!(status, JournalStatus::Started) {
        WorkspaceReplayPublication::Promote
    } else {
        WorkspaceReplayPublication::CompareTerminal
    }
}

/// The last observed replacement is the candidate retained by recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_replay_latest_rule(count, result)))]
pub fn workspace_replay_latest(count: usize) -> Option<usize> {
    if count == 0 {
        None
    } else {
        Some(count - 1)
    }
}

/// No staged record can replace the original while it is itself still Started.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_replay_candidate_rule(status, result)))]
pub fn workspace_replay_candidate_allowed(status: JournalStatus) -> bool {
    !matches!(status, JournalStatus::Started)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceJournalObservation<T, E> {
    Found(T),
    Missing,
    Failed(E),
}

/// Continue without a journal entry only when the filesystem reports it absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observed_entry_rule(observation, result)))]
pub fn workspace_observed_entry<T, E>(observation: WorkspaceJournalObservation<T, E>) -> Result<Option<T>, E> {
    match observation {
        WorkspaceJournalObservation::Found(value) => Ok(Some(value)),
        WorkspaceJournalObservation::Missing => Ok(None),
        WorkspaceJournalObservation::Failed(error) => Err(error),
    }
}

/// A read failure provides evidence of absence only for a missing entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observed_absence_rule(observation, result)))]
pub fn workspace_observed_absence<T, E>(observation: WorkspaceJournalObservation<T, E>) -> bool {
    matches!(observation, WorkspaceJournalObservation::Missing)
}

/// A shared move with no Workspace marker publishes under the unbound artifact name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_artifact_rule(workspace, result)))]
pub fn shared_move_uses_artifact_name<W>(workspace: Option<W>) -> bool {
    workspace.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceRequestIdentity<'a> {
    pub workspace: &'a [u8],
    pub operation: &'a [u8],
    pub digest: &'a [u8],
}

/// Replay binds the decoded request to the record and to its computed payload digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_request_identity_rule(request, record, computed@, result)))]
pub fn workspace_request_identity_matches(
    request: WorkspaceRequestIdentity<'_>,
    record: WorkspaceRequestIdentity<'_>,
    computed: &[u8],
) -> bool {
    exact_bytes(request.digest, computed)
        && exact_bytes(request.operation, record.operation)
        && exact_bytes(request.digest, record.digest)
        && exact_bytes(request.workspace, record.workspace)
}

/// An admissible decoded Workspace operation has one safe directory name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_request_name_rule(name, result)))]
pub fn workspace_request_name_allowed(name: &[u8]) -> bool {
    crate::decisions::safe_component(name)
}

/// A persisted prepare request must use the same bounded clone depth as live prepare.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_prepare_depth_rule(depth, result)))]
pub fn workspace_prepare_depth_allowed(depth: u32) -> bool {
    1 <= depth && depth <= 1_000
}
