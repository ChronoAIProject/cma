use cma_runtime_wire::home_request_equality::RetainedHomeRequest;
use cma_sandbox_domain::background_checkpoint_records::{
    background_checkpoint_preserved, SandboxBackgroundCheckpoint,
};
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_record<Request: RetainedHomeRequest>(
    left: &SandboxBackgroundCheckpoint<Request>, right: &SandboxBackgroundCheckpoint<Request>,
) {
    let equal = background_checkpoint_preserved(Some(left), Some(right));
    assert(equal ==> left.started_at@ == right.started_at@); // checks background_checkpoint_record_rule with background_checkpoint_record_client::check_checkpoint_record in background_checkpoint_record::ordinary_save_requires_the_entire_retained_background_checkpoint
    assert(equal ==> left.plan.image@ == right.plan.image@);
    assert(equal ==> left.progress.cancelled == right.progress.cancelled);
    let missing = background_checkpoint_preserved(Some(left), None);
    let introduced = background_checkpoint_preserved(None, Some(right));
    let absent = background_checkpoint_preserved::<Request>(None, None);
    assert(absent && !missing && !introduced);
}

} // verus!
