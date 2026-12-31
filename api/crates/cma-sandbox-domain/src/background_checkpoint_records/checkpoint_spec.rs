use super::plan::background_checkpoint_plan_equality_rule;
use super::progress::background_checkpoint_progress_equality_rule;
use super::work::background_checkpoint_work_equality_rule;

verus! {

pub open spec fn background_checkpoint_record_rule<Request: RetainedHomeRequest>(
    current: Option<&SandboxBackgroundCheckpoint<Request>>,
    next: Option<&SandboxBackgroundCheckpoint<Request>>,
    equal: bool,
) -> bool {
    equal == ((current is Some) == (next is Some)
        && (current is Some ==> current->0.started_at@ == next->0.started_at@
            && background_checkpoint_plan_equality_rule(&current->0.plan, &next->0.plan, true)
            && background_checkpoint_progress_equality_rule(&current->0.progress, &next->0.progress, true)
            && background_checkpoint_work_equality_rule(&current->0.work, &next->0.work, true)))
}

} // verus!
