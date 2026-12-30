verus! {

pub open spec fn measured_timeline_count_rule(slices: usize, captures: usize, result: Result<(), MeasuredTimelineChange>) -> bool {
    match result {
        Ok(()) => slices == captures,
        Err(MeasuredTimelineChange::Count) => slices != captures,
        Err(MeasuredTimelineChange::Source) => false,
    }
}

pub open spec fn measured_timeline_revision_rule(slice: u64, capture: u64, result: Result<(), MeasuredTimelineChange>) -> bool {
    match result {
        Ok(()) => slice == capture,
        Err(MeasuredTimelineChange::Source) => slice != capture,
        Err(MeasuredTimelineChange::Count) => false,
    }
}

}
