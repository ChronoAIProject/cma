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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceJournalErrorKind {
    NotFound,
    Other,
}

/// Continue without a journal entry only when the filesystem reports it absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observed_entry_rule(observation, result)))]
pub fn workspace_observed_entry<T, E>(
    observation: Result<T, (WorkspaceJournalErrorKind, E)>,
) -> Result<Option<T>, E> {
    match observation {
        Ok(value) => Ok(Some(value)),
        Err((WorkspaceJournalErrorKind::NotFound, _)) => Ok(None),
        Err((WorkspaceJournalErrorKind::Other, error)) => Err(error),
    }
}

/// A read failure provides evidence of absence only for a missing entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observed_absence_rule(observation, result)))]
pub fn workspace_observed_absence<T, E>(observation: Result<Option<T>, E>) -> bool {
    matches!(observation, Ok(None))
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspacePrepareSource<'a> {
    Init,
    Clone { url: &'a str, reference: Option<&'a str> },
    Snapshot { url: &'a str, reference: Option<&'a str> },
    Archive { url: &'a str, commit: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspacePrepareCheck<'a> {
    Ready,
    Git { url: &'a str, reference: Option<&'a str>, allow_local: bool },
    Archive { url: &'a str, commit: &'a str },
}

/// Only Clone may use the local Git override, and an archive must check its exact commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_prepare_source_rule(source, allow_local, result)))]
pub fn workspace_prepare_check(source: WorkspacePrepareSource<'_>, allow_local: bool) -> WorkspacePrepareCheck<'_> {
    match source {
        WorkspacePrepareSource::Init => WorkspacePrepareCheck::Ready,
        WorkspacePrepareSource::Clone { url, reference } => {
            WorkspacePrepareCheck::Git { url, reference, allow_local }
        }
        WorkspacePrepareSource::Snapshot { url, reference } => {
            WorkspacePrepareCheck::Git { url, reference, allow_local: false }
        }
        WorkspacePrepareSource::Archive { url, commit } => WorkspacePrepareCheck::Archive { url, commit },
    }
}

/// An optional receipt can be absent, but an observed refusal cannot be ignored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_optional_receipt_rule(observed, result)))]
pub fn workspace_optional_receipt_allowed(observed: Option<bool>) -> bool {
    match observed {
        Some(valid) => valid,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceStoredFailure<'a> {
    pub code: &'a [u8],
    pub detail: &'a str,
    pub retryable: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceFailureDisposition {
    Missing,
    Invalid,
    Retain,
}

/// Require typed terminal evidence and enforce any supplied operation-specific code.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_stored_failure_rule(failure, expected, result)))]
pub fn workspace_stored_failure(
    failure: Option<WorkspaceStoredFailure<'_>>,
    expected: Option<&[u8]>,
) -> WorkspaceFailureDisposition {
    match failure {
        None => WorkspaceFailureDisposition::Missing,
        Some(failure) if crate::admission::journal_failure(failure.code, failure.detail, failure.retryable, expected) => {
            WorkspaceFailureDisposition::Retain
        }
        Some(_) => WorkspaceFailureDisposition::Invalid,
    }
}

/// A derived shared-move receipt must have a native filename to retain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_move_component_rule(component, result)))]
pub fn shared_move_component<C>(component: Option<C>) -> Result<C, ()> {
    match component {
        Some(component) => Ok(component),
        None => Err(()),
    }
}
