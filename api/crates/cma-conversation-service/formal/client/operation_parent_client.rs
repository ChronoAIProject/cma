use vstd::prelude::*;
use cma_conversation_service::operation_parent::rules::{operation_parent, ParentPlan};
use cma_sandbox_domain::status::SandboxStatus;

verus! {

pub fn check_operation_parent(
    status: SandboxStatus, checkpoint: Option<&u8>, claim: Option<&u16>, operation: Option<&u32>,
) {
    let denied = operation_parent(SandboxStatus::Pausing, None::<&u8>, Some(&2u16), Some(&3u32));
    assert(denied == ParentPlan::Conflict); // checks operation_parent_rule with operation_parent_client::check_operation_parent in operation_parent::operation_parent_preserves_admission_order
    let accepted = operation_parent(SandboxStatus::Active, None::<&u8>, Some(&2u16), None::<&u32>);
    assert(accepted == ParentPlan::Enter);
    let result = operation_parent(status, checkpoint, claim, operation);
    assert(result is Checkpoint <==> checkpoint is Some);
    assert(result is Enter ==> status is Active && checkpoint is None);
    assert(result is Queue ==> claim is None && (status is Paused || operation is Some));
    assert(result is Corrupt ==> operation is None && claim is None);
}

}
