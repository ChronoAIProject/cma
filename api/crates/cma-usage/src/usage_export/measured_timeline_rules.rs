#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_timeline_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredTimelineChange {
    Count,
    Source,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_timeline_count_rule(slices, captures, result)
))]
pub fn measured_timeline_count(
    slices: usize,
    captures: usize,
) -> Result<(), MeasuredTimelineChange> {
    if slices == captures {
        Ok(())
    } else {
        Err(MeasuredTimelineChange::Count)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_timeline_revision_rule(slice, capture, result)
))]
pub fn measured_timeline_revision(slice: u64, capture: u64) -> Result<(), MeasuredTimelineChange> {
    if slice == capture {
        Ok(())
    } else {
        Err(MeasuredTimelineChange::Source)
    }
}
