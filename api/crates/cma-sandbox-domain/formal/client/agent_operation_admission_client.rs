use cma_sandbox_domain::agent_operation::admission::{
    admit_operation_approval, valid_operation_approval_id,
};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_operation_approval_id(id: &str)
    requires id@.len() == 0,
{
    let blank = valid_operation_approval_id(id);
    assert(!blank); // checks operation_approval_id_rule with agent_operation_admission_client::check_operation_approval_id in agent_operation_admission::operation_intent_preserves_approval_identifier_and_decision
}

pub fn check_operation_approval_admission(id: String, decision: u8) {
    let ghost original = id@;
    let result = admit_operation_approval(id, decision);
    proof { reveal_strlit("agent.operation.intent"); }
    assert(match result { Ok((id, retained)) => id@ == original && retained == decision, Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.operation.intent"@, _ => false }); // checks operation_approval_admission_rule with agent_operation_admission_client::check_operation_approval_admission in agent_operation_admission::operation_intent_preserves_approval_identifier_and_decision
}

}
