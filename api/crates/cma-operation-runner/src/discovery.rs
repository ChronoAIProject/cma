//! Check scoped discovery rows and select the continuation.

use cma_sandbox_domain::placement::{ScopedCursor, WorkScope};

use crate::writer::continuation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectionPageRead<'a> {
    Invalid,
    Empty,
    Read {
        buckets: Option<&'a [u16]>,
        row_limit: i64,
    },
}

/// Rule — Validate the requested limit before skipping an empty shard scope. A read keeps the exact scope and asks for one extra row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_page_read_result(limit, maximum, buckets, result)))]
pub fn connection_page_read(
    limit: u16,
    maximum: u16,
    buckets: Option<&[u16]>,
) -> ConnectionPageRead<'_> {
    if limit == 0 || limit > maximum {
        return ConnectionPageRead::Invalid;
    }
    if matches!(buckets, Some(buckets) if buckets.is_empty()) {
        return ConnectionPageRead::Empty;
    }
    ConnectionPageRead::Read {
        buckets,
        row_limit: limit as i64 + 1,
    }
}

/// Rule — A connection page discards the extra row and sets a continuation only when more rows arrived than the requested limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_page_has_more_result(rows, limit, result)))]
pub fn connection_page_has_more(rows: usize, limit: u16) -> bool {
    rows > limit as usize
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct OutsidePlacement;

/// Rule — Append exactly the observed row if its placement is current and assigned.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_row_result(
    old(rows)@, final(rows)@, scope, revision, shard, canonical_shard, candidate, result,
)))]
pub fn append_discovery_row<T>(
    rows: &mut Vec<T>,
    candidate: T,
    scope: &WorkScope<'_>,
    revision: u64,
    shard: u16,
    canonical_shard: u16,
) -> Result<(), OutsidePlacement> {
    if !scope.accepts_placement(revision, shard, canonical_shard) {
        return Err(OutsidePlacement);
    }
    rows.push(candidate);
    Ok(())
}

/// Rule — The cursor names the last accepted row and the placement revision on a full page.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures cursor_result(rows, limit, placement_revision, result),
))]
pub fn discovery_cursor<Row>(
    rows: &[Row],
    limit: u16,
    placement_revision: u64,
) -> Option<ScopedCursor<&Row>> {
    if !continuation(rows.len(), limit) {
        return None;
    }
    Some(ScopedCursor {
        placement_revision,
        after: &rows[rows.len() - 1],
    })
}
