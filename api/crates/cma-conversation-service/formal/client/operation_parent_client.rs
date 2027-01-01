use vstd::prelude::*;
use cma_conversation_service::operation_parent::rules::{operation_parent, operation_parent_identity, ParentPlan};
use cma_sandbox_domain::status::SandboxStatus;

verus! {

pub fn check_operation_parent_identity(sandbox: &str, owner: &str, parent: Option<(&str, &str)>) {
    proof { reveal_strlit("sandbox"); reveal_strlit("owner"); reveal_strlit("other"); }
    let foreign = operation_parent_identity("sandbox", "owner", Some(("sandbox", "other")));
    assert(!foreign); // checks operation_parent_identity_rule with operation_parent_client::check_operation_parent_identity in operation_parent::operation_parent_requires_the_original_sandbox_and_owner
    let different = operation_parent_identity("sandbox", "owner", Some(("other", "owner")));
    assert(!different);
    let matching = operation_parent_identity("sandbox", "owner", Some(("sandbox", "owner")));
    assert(matching);
    let absent = operation_parent_identity("sandbox", "owner", None);
    assert(!absent);
    let valid = operation_parent_identity(sandbox, owner, parent);
    assert(valid ==> parent is Some && (parent->Some_0).0@ == sandbox@ && (parent->Some_0).1@ == owner@);
}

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
