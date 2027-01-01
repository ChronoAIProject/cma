//! Authority for reusing a stored daily allocation projection.
use crate::{
    range::Range,
    sandbox_metrics::allocation::PROJECTION_VERSION,
    sandbox_usage::{
        transition::{compute_stopped, equivalent_allocation, without_compute},
        Allocation,
    },
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_rollup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationRollupSource<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub created_at: u64,
    pub revision: u64,
    pub status: &'a str,
    pub allocation: &'a Allocation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedAllocationRollup<'a> {
    pub version: u32,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub day: u64,
    pub range: Range,
    pub source_watermark: u64,
    pub tail_seconds: u64,
    pub has_continuity: bool,
    pub start_closed: bool,
    pub complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    allocation_rollup_authority_rule(source, requested, retained, allowed)
))]
pub fn allocation_rollup_authority(
    source: &AllocationRollupSource<'_>,
    requested: Range,
    retained: &RetainedAllocationRollup<'_>,
) -> bool {
    retained.version == PROJECTION_VERSION as u32
        && retained.has_continuity
        && (retained.tail_seconds == 0
            || !compute_stopped(source.status)
            || equivalent_allocation(
                &without_compute(source.allocation.clone()),
                source.allocation,
            ))
        && retained.day == requested.from - requested.from % 86_400
        && retained.range.from == requested.from
        && retained.range.to == requested.to
        && source.sandbox == retained.sandbox
        && source.owner == retained.owner
        && (source.revision == retained.source_watermark
            || (source.revision > retained.source_watermark
                && (retained.start_closed || source.created_at >= requested.from)
                && retained.complete
                && retained.tail_seconds == 0))
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    allocation_rollup_raw_source_rule(requested@, id, selected)
))]
pub fn allocation_rollup_raw_source(requested: &[&str], id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= requested.len(),
            forall|previous: int| 0 <= previous < index ==> (#[trigger] requested@[previous])@ != id@,
        decreases requested.len() - index
    ))]
    while index < requested.len() {
        if requested[index] == id {
            return true;
        }
        index += 1;
    }
    false
}
