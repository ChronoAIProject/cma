//! Read targets for retained answer deliverables.

use crate::document_artifacts::DocumentRevision;

pub(super) fn deliverable_revision_cursor(requested: u64) -> Option<u64> {
    requested.checked_sub(1)
}

pub(super) fn deliverable_revision_index(
    rows: &[DocumentRevision],
    requested: u64,
) -> Option<usize> {
    rows.iter().position(|row| row.revision == requested)
}

pub(super) fn deliverable_file_read_limit(recorded_size: u64) -> u64 {
    recorded_size.max(1)
}

pub(super) fn deliverable_receipt_path_agrees(requested: &str, received: &str) -> bool {
    requested == received
}
