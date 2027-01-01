use cma_sandbox_domain::background_checkpoint_records::{
    background_checkpoint_work_value, same_background_checkpoint_work, BackgroundCheckpointWork,
};
use vstd::prelude::*;

verus! {

pub fn check_background_checkpoint_work(left: &BackgroundCheckpointWork, right: &BackgroundCheckpointWork) {
    let equal = same_background_checkpoint_work(left, right);
    let ghost retained = background_checkpoint_work_value(left);
    let ghost candidate = background_checkpoint_work_value(right);
    assert(equal ==> retained.1 == candidate.1); // checks background_checkpoint_work_equality_rule with background_checkpoint_work_client::check_background_checkpoint_work in background_checkpoint_work::retains_schedule_and_writer_lease
    assert(equal ==> retained.0 == candidate.0 && retained.2 == candidate.2 && retained.3 == candidate.3);
    let identical = same_background_checkpoint_work(left, left);
    assert(identical);
    assert(retained.1 != candidate.1 ==> !equal);
}

} // verus!
