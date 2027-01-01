//! The direct reuse path for a stored allocation projection.
use crate::{
    range::Range,
    sandbox_metrics::{MetricsError, Result},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_bucket_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(direct => ensures
    bucket_direct_read_rule(requested, retained, has_continuity, direct)
))]
pub fn bucket_direct_read(requested: Range, retained: Range, has_continuity: bool) -> bool {
    requested.from == retained.from && requested.to == retained.to && has_continuity
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DAY: u64 = 86_400;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AllocationDelta<'a> {
    pub sandbox_id: &'a str,
    pub after_revision: u64,
    pub through_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_read_admission_rule(enabled, result)))]
pub fn bucket_read_admission(enabled: bool) -> Result<()> {
    if enabled {
        Ok(())
    } else {
        Err(MetricsError::ViewDisabled)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures bucket_cold_read_rule(cached, required)))]
pub fn bucket_cold_read(cached: usize) -> bool {
    cached == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures bucket_followup_read_rule(pending, required)))]
pub fn bucket_followup_read(pending: usize) -> bool {
    pending > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(slice =>
    requires from < through, from <= u64::MAX - 86_400,
    ensures bucket_read_slice_rule(from, through, slice)
))]
pub fn bucket_read_slice(from: u64, through: u64) -> (u64, Range) {
    let day = from - from % DAY;
    (
        day,
        Range {
            from,
            to: (day + DAY).min(through),
        },
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(request =>
    ensures bucket_delta_request_rule(sandbox_id, current, retained, request)
))]
pub fn bucket_delta_request(
    sandbox_id: &str,
    current: u64,
    retained: Option<u64>,
) -> Option<AllocationDelta<'_>> {
    let Some(after_revision) = retained else {
        return None;
    };
    Some(AllocationDelta {
        sandbox_id,
        after_revision,
        through_revision: current,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BucketProjectionSource {
    Direct,
    Boundary,
    Seek,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_projection_source_rule(source, requested, retained, continuity, result)
))]
pub fn bucket_projection_source(
    source: Result<bool>,
    requested: Range,
    retained: Range,
    continuity: bool,
) -> Result<BucketProjectionSource> {
    match source {
        Err(error) => Err(error),
        Ok(false) => Ok(BucketProjectionSource::Seek),
        Ok(true) if bucket_direct_read(requested, retained, continuity) => {
            Ok(BucketProjectionSource::Direct)
        }
        Ok(true) => Ok(BucketProjectionSource::Boundary),
    }
}
