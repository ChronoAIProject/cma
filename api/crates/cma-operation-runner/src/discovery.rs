//! Check scoped discovery rows and select the continuation.

use cma_sandbox_domain::placement::{ScopedCursor, WorkScope};

use crate::writer::continuation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_spec.rs");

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
