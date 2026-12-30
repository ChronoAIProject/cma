use cma_runtime_wire::home_snapshot_equality::{snapshot_export_equal, snapshot_observation_equal};
use cma_sandbox_contract::home_snapshot_equality::{snapshot_job_equal, snapshot_view_equal};

verus! {

pub open spec fn background_checkpoint_progress_equality_rule(
    left: &SandboxBackgroundCheckpointProgress,
    right: &SandboxBackgroundCheckpointProgress,
    equal: bool,
) -> bool {
    equal == ((left.published, left.cancelled) == (right.published, right.cancelled)
        && (left.snapshot is Some) == (right.snapshot is Some)
        && (left.view is Some) == (right.view is Some)
        && (left.job is Some) == (right.job is Some)
        && (left.uploaded is Some) == (right.uploaded is Some)
        && (left.snapshot is Some ==> snapshot_observation_equal(&left.snapshot->0, &right.snapshot->0))
        && (left.view is Some ==> snapshot_view_equal(&left.view->0, &right.view->0))
        && (left.job is Some ==> snapshot_job_equal(&left.job->0, &right.job->0))
        && (left.uploaded is Some ==> snapshot_export_equal(&left.uploaded->0, &right.uploaded->0)))
}

} // verus!
