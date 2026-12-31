use cma_sandbox_domain::background_checkpoint_records::{
    same_background_checkpoint_progress, SandboxBackgroundCheckpointProgress,
};
use vstd::prelude::*;

verus! {

pub fn check_background_checkpoint_progress(
    left: &SandboxBackgroundCheckpointProgress,
    right: &SandboxBackgroundCheckpointProgress,
) {
    let equal = same_background_checkpoint_progress(left, right);
    assert(equal ==> left.cancelled == right.cancelled); // checks background_checkpoint_progress_equality_rule with background_checkpoint_progress_client::check_background_checkpoint_progress in background_checkpoint_progress::ordinary_save_keeps_exact_progress_observations
    assert(equal ==> left.published == right.published);
    assert(equal ==> (left.snapshot is Some) == (right.snapshot is Some));
    assert(equal ==> (left.view is Some) == (right.view is Some));
    assert(equal ==> (left.job is Some) == (right.job is Some));
    assert(equal ==> (left.uploaded is Some) == (right.uploaded is Some));
    let absent = SandboxBackgroundCheckpointProgress {
        snapshot: None, view: None, job: None, uploaded: None, published: false, cancelled: false,
    };
    let cancelled = SandboxBackgroundCheckpointProgress {
        snapshot: None, view: None, job: None, uploaded: None, published: false, cancelled: true,
    };
    let same = same_background_checkpoint_progress(&absent, &absent);
    let changed = same_background_checkpoint_progress(&absent, &cancelled);
    assert(same && !changed);
}

} // verus!
