//! Status projection for verified answer deliverables and receipt candidates.

use cma_documents::deliverable_reference::DeliverableStatus;

/// Failure observations from the file, artifact and document readers.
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
pub fn deliverable_revision_status(current: u64, requested: u64) -> DeliverableStatus {
    if current == requested {
        DeliverableStatus::Ready
    } else {
        DeliverableStatus::VersionChanged
    }
}

/// Receipts require verified bytes, including a verified retained revision.
pub fn may_confirm_deliverable(status: DeliverableStatus) -> bool {
    matches!(
        status,
        DeliverableStatus::Ready | DeliverableStatus::VersionChanged
    )
}
