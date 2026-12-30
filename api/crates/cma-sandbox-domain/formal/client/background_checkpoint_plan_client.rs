use cma_runtime_wire::home_request_equality::RetainedHomeRequest;
use cma_sandbox_domain::background_checkpoint_records::{
    checkpoint_conversation_fields, same_background_checkpoint_plan, SandboxBackgroundCheckpointPlan,
};
use vstd::prelude::*;

verus! {

pub fn check_background_checkpoint_plan<Request: RetainedHomeRequest>(
    left: &SandboxBackgroundCheckpointPlan<Request>,
    right: &SandboxBackgroundCheckpointPlan<Request>,
) {
    let equal = same_background_checkpoint_plan(left, right);
    assert(equal ==> left.image@ == right.image@); // checks background_checkpoint_plan_equality_rule with background_checkpoint_plan_client::check_background_checkpoint_plan in background_checkpoint_plan::retains_original_image_runtime_and_conversations
    assert(equal ==> left.snapshot.capture_id@ == right.snapshot.capture_id@);
    assert(equal ==> left.snapshot.epoch == right.snapshot.epoch);
    assert(equal ==> left.runtime.bound_at@ == right.runtime.bound_at@);
    assert(equal ==> left.conversations@.len() == right.conversations@.len());
    proof {
        if equal && 0 < left.conversations@.len() {
            assert(checkpoint_conversation_fields(&left.conversations@[0])
                == checkpoint_conversation_fields(&right.conversations@[0]));
            assert(left.conversations@[0].agent_id@ == right.conversations@[0].agent_id@);
            assert(left.conversations@[0].conversation_id@ == right.conversations@[0].conversation_id@);
        }
    }
    assert(left.image@ != right.image@ ==> !equal);
}

} // verus!
