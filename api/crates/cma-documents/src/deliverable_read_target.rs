//! Read targets for retained answer deliverables.

use crate::document_artifacts::DocumentRevision;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_read_target_spec.rs");

/// Rule — A nonzero requested revision sets the exclusive cursor immediately before it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_revision_cursor_result(requested, result)))]
pub fn deliverable_revision_cursor(requested: u64) -> Option<u64> {
    if requested == 0 {
        None
    } else {
        Some(requested - 1)
    }
}

/// Rule — Select the first exact revision in the returned page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_revision_index_result(rows@, requested, result)))]
pub fn deliverable_revision_index(rows: &[DocumentRevision], requested: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), no_deliverable_revision(rows@, requested, index as int),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if rows[index].revision == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — The request allows the retained length, with a minimum read allowance of one byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_file_read_limit_result(recorded_size, result)))]
pub fn deliverable_file_read_limit(recorded_size: u64) -> u64 {
    if recorded_size == 0 {
        1
    } else {
        recorded_size
    }
}

/// Rule — Accept a receipt only for the exact requested file path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_receipt_path_result(requested, received, result)))]
pub fn deliverable_receipt_path_agrees(requested: &str, received: &str) -> bool {
    requested == received
}
