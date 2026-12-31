//! Validate decoded Workspace requests and retained failures.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
include!("workspace_journal_rules_spec.rs");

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
