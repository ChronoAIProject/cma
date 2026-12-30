use cma_usage::{measured_timeline_count, measured_timeline_revision, MeasuredTimelineChange};
use vstd::prelude::*;

verus! {

fn check_measured_timeline_count() {
    let different = measured_timeline_count(2, 3);
    assert(different matches Err(MeasuredTimelineChange::Count)); // checks measured_timeline_count_rule as export_measured_timeline_count with check_measured_timeline_count in measured_usage::measured_timeline_keeps_count_revision_and_digest_priority
    let equal = measured_timeline_count(2, 2);
    assert(equal is Ok);
}

fn check_measured_timeline_revision() {
    let later_capture = measured_timeline_revision(7, 8);
    assert(later_capture matches Err(MeasuredTimelineChange::Source)); // checks measured_timeline_revision_rule as export_measured_timeline_revision with check_measured_timeline_revision in measured_usage::measured_timeline_keeps_count_revision_and_digest_priority
    let equal = measured_timeline_revision(7, 7);
    assert(equal is Ok);
}

}
