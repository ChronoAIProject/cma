//! Pure limits and cursor options for allocation ledger reads.
use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AllocationReadPath {
    Overlap,
    SnapshotSlice,
    RevisionSeek,
    ColdRange,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocationReadAdmission {
    Busy,
    Empty,
    Read,
}

#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures
    allocation_read_admission_rule(path, requested, range, admission)
))]
pub fn allocation_read_admission(
    path: AllocationReadPath,
    requested: usize,
    range: Range,
) -> AllocationReadAdmission {
    let allowed = match path {
        AllocationReadPath::Overlap | AllocationReadPath::SnapshotSlice => {
            requested <= 200 && range.seconds() <= 86_400
        }
        AllocationReadPath::RevisionSeek => {
            requested <= 200 && range.from < range.to && range.seconds() <= 86_400
        }
        AllocationReadPath::ColdRange => {
            requested <= 8
                && range.from < range.to
                && range.to <= i64::MAX as u64
                && range.seconds() <= 30 * 86_400
        }
    };
    if !allowed {
        AllocationReadAdmission::Busy
    } else if requested == 0 {
        AllocationReadAdmission::Empty
    } else {
        AllocationReadAdmission::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures
    allocation_revision_bounds_rule(after, through, bounds)
))]
pub fn allocation_revision_bounds(after: u64, through: u64) -> Option<(i64, i64)> {
    if after >= through || through > i64::MAX as u64 {
        None
    } else {
        Some((after as i64, through as i64))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures
    allocation_signed_time_rule(timestamp, signed)
))]
pub fn allocation_signed_time(timestamp: u64) -> i64 {
    if timestamp <= i64::MAX as u64 {
        timestamp as i64
    } else {
        i64::MIN + (timestamp - (i64::MAX as u64 + 1)) as i64
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(server_order => ensures
    allocation_revision_seek_rule(path, server_order)
))]
pub fn allocation_revision_seek(path: AllocationReadPath) -> bool {
    matches!(path, AllocationReadPath::RevisionSeek)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationReadQuery {
    pub from: i64,
    pub to: i64,
    pub include_exact_start: bool,
    pub revision_seek: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures
    allocation_read_query_rule(path, range, &query)
))]
pub fn allocation_read_query(path: AllocationReadPath, range: Range) -> AllocationReadQuery {
    AllocationReadQuery {
        from: allocation_signed_time(range.from),
        to: allocation_signed_time(range.to),
        include_exact_start: !matches!(path, AllocationReadPath::Overlap),
        revision_seek: allocation_revision_seek(path),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationEventBatchLimit {
    pub count: usize,
    pub bytes: usize,
    pub admitted: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    allocation_event_batch_limit_rule(count, bytes, incoming, &next)
))]
pub fn allocation_event_batch_limit(
    count: usize,
    bytes: usize,
    incoming: usize,
) -> AllocationEventBatchLimit {
    let count = count.saturating_add(1);
    let bytes = bytes.saturating_add(incoming);
    AllocationEventBatchLimit { count, bytes, admitted: count <= 100_000 && bytes <= 64 * 1024 * 1024 }
}
