use cma_sandbox_domain::agent_operation::{AgentOperationIntent, AgentOperationKind};
use vstd::prelude::*;

verus! {

pub fn check_operation_intent_kind(intent: &AgentOperationIntent) {
    let kind = intent.kind();
    let ghost exact =
        (kind is RefreshContext <==> intent is RefreshContext)
        && (kind is UpdateSettings <==> intent is UpdateSettings)
        && (kind is SendMessage <==> intent is SendMessage)
        && (kind is Steer <==> intent is Steer)
        && (kind is Interrupt <==> intent is Interrupt)
        && (kind is AnswerApproval <==> intent is AnswerApproval);
    assert(exact); // checks operation_intent_kind_rule with agent_operation_kind_client::check_operation_intent_kind in agent_operation_admission::operation_kind_keeps_the_original_variant
    let interrupt = AgentOperationIntent::Interrupt;
    let kind = interrupt.kind();
    assert(kind is Interrupt);
}

} // verus!
