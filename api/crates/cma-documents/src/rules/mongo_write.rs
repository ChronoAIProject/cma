//! Plain plans for the document transaction adapters.

use super::{generation_flag, DocumentError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_write_spec.rs");

/// Rule — The first transaction attempt and at most four retries are permitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_attempts_result(result)))]
pub fn document_attempts() -> [u32; 5] {
    [0, 1, 2, 3, 4]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteFailure {
    Driver { confirmed_retry: bool },
    Domain(DocumentError),
}

/// Rule — Only a confirmed retryable driver failure permits another transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_failure_result(failure, result)))]
pub fn write_failure(failure: WriteFailure) -> Result<(), DocumentError> {
    match failure {
        WriteFailure::Driver {
            confirmed_retry: true,
        } => Ok(()),
        WriteFailure::Driver {
            confirmed_retry: false,
        } => Err(DocumentError::Unavailable),
        WriteFailure::Domain(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentWriteAction {
    Commit,
    AbortAndReturn(Result<bool, DocumentError>),
    AbortAndRetry,
}

/// Rule — Commit only an applied write. Abort on a miss or error and preserve its exact result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_write_action_result(staged, result)))]
pub fn document_write_action(staged: Result<bool, WriteFailure>) -> DocumentWriteAction {
    match staged {
        Ok(true) => DocumentWriteAction::Commit,
        Ok(false) => DocumentWriteAction::AbortAndReturn(Ok(false)),
        Err(failure) => match write_failure(failure) {
            Ok(()) => DocumentWriteAction::AbortAndRetry,
            Err(error) => DocumentWriteAction::AbortAndReturn(Err(error)),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentCas<'a> {
    pub document: &'a str,
    pub owner: &'a str,
    pub expected_revision: i64,
}

/// Rule — A CAS selects exactly the named document, owner and prior revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_cas_result(document, owner, expected_revision, result)))]
pub fn document_cas<'a>(
    document: &'a str,
    owner: &'a str,
    expected_revision: i64,
) -> DocumentCas<'a> {
    DocumentCas {
        document,
        owner,
        expected_revision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerFence<'a> {
    pub owner_hash: &'a str,
    pub schema: Option<i64>,
    pub expected_fence: Option<i64>,
    pub increment: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerFenceGuard {
    Deletion(i64),
    Publication,
    Settlement,
}

/// Rule — Increase the exact owner's fence by one under the operation's existing predicate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_fence_result(owner_hash, guard, result)))]
pub fn owner_fence(owner_hash: &str, guard: OwnerFenceGuard) -> OwnerFence<'_> {
    let (schema, expected_fence) = match guard {
        OwnerFenceGuard::Deletion(fence) => (None, Some(fence)),
        OwnerFenceGuard::Publication => (Some(1), None),
        OwnerFenceGuard::Settlement => (None, None),
    };
    OwnerFence {
        owner_hash,
        schema,
        expected_fence,
        increment: 1,
    }
}

/// Rule — An audit is a tombstone only at the persisted 64-bit tombstone version.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TOMBSTONE_VERSION: i64 = 2;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_version_result(version, result)))]
pub fn tombstone_version(version: Option<i64>) -> bool {
    match version {
        Some(value) => value == TOMBSTONE_VERSION,
        None => false,
    }
}

/// Rule — A namespace already recorded in the ledger requires binding.
/// Otherwise the stored generation flag decides and an invalid flag is an error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_binding_result(namespace, flag_present, flag, result)))]
pub fn publication_binding(
    namespace: bool,
    flag_present: bool,
    flag: Option<bool>,
) -> Result<bool, DocumentError> {
    if namespace {
        Ok(true)
    } else {
        generation_flag(flag_present, flag)
    }
}

/// Rule — A fenced publication cannot insert a missing legacy source marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_source_marker_result(fenced, result)))]
pub fn missing_source_marker(fenced: bool) -> Result<(), DocumentError> {
    if fenced {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct GrantWrite<'a> {
    pub document: DocumentCas<'a>,
    pub recipient: &'a str,
}

/// Rule — Fence the exact recipient and compare the owner and revision of the original Document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_selector_result(metadata, revision, recipient, result)))]
pub fn grant_selector<'a>(
    metadata: &'a super::DocumentView,
    revision: u64,
    recipient: &'a str,
) -> Result<GrantWrite<'a>, DocumentError> {
    let revision = super::mongo_records::bson_revision(revision)?;
    Ok(GrantWrite {
        document: document_cas(
            metadata.id.as_str(),
            metadata.owner_subject.as_str(),
            revision,
        ),
        recipient,
    })
}
