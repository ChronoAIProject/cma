//! Status projection for verified answer deliverables and receipt candidates.

use crate::deliverable_reference::DeliverableStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_status_spec.rs");

/// Failure observations from the file, artifact and document readers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedDeliverableFailure {
    ContentChanged,
    FileMissing,
    FileTooLarge,
    FileNotReady,
    FileAccessRefused,
    ArtifactAccessRefused,
    DocumentMissing,
    Other,
}

/// Preserve the successful status or project the reader's observed failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_read_status_result(observed, result)))]
pub fn deliverable_read_status(
    observed: Result<DeliverableStatus, ObservedDeliverableFailure>,
) -> DeliverableStatus {
    use ObservedDeliverableFailure::*;
    match observed {
        Ok(status) => status,
        Err(ContentChanged) => DeliverableStatus::Changed,
        Err(FileMissing) => DeliverableStatus::Missing,
        Err(FileTooLarge) => DeliverableStatus::TooLarge,
        Err(FileNotReady) => DeliverableStatus::NotReady,
        Err(FileAccessRefused | ArtifactAccessRefused | DocumentMissing) => {
            DeliverableStatus::Denied
        }
        Err(Other) => DeliverableStatus::Unavailable,
    }
}

/// Retained document bytes remain usable after the current revision changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_revision_status_result(current, requested, result)))]
pub fn deliverable_revision_status(current: u64, requested: u64) -> DeliverableStatus {
    if current == requested {
        DeliverableStatus::Ready
    } else {
        DeliverableStatus::VersionChanged
    }
}

/// Receipts require verified bytes, including a verified retained revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_confirm_deliverable_result(status, result)))]
pub fn may_confirm_deliverable(status: DeliverableStatus) -> bool {
    matches!(
        status,
        DeliverableStatus::Ready | DeliverableStatus::VersionChanged
    )
}
