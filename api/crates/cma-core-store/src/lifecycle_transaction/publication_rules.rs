//! Decide which refusal a failed lifecycle publication write reports.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("publication_rules_spec.rs");

/// The row that a lifecycle publication writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationRow {
    Aggregate,
    Log,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationWriteFailure {
    Duplicate,
    SequenceConflict,
    Driver,
}

/// Rule — A taken log position is a sequence conflict. Only a duplicate key is a domain refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures publication_write_failure_rule(duplicate_key, row, failure)))]
pub fn publication_write_failure(
    duplicate_key: bool,
    row: PublicationRow,
) -> PublicationWriteFailure {
    if !duplicate_key {
        return PublicationWriteFailure::Driver;
    }
    match row {
        PublicationRow::Aggregate => PublicationWriteFailure::Duplicate,
        PublicationRow::Log => PublicationWriteFailure::SequenceConflict,
    }
}
