use cma_sandbox_domain::agent_operation::{
    operation_payload_from_digest, AgentOperationIntent, AgentOperationKind, OperationPayloadKind,
};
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

pub fn check_operation_payload_projection(kind: OperationPayloadKind, digest: String) {
    let ghost observed = digest;
    let intent = operation_payload_from_digest(kind, digest);
    let ghost exact = match &intent {
        AgentOperationIntent::SendMessage { payload_sha256 } => kind is SendMessage && *payload_sha256 == observed,
        AgentOperationIntent::Steer { payload_sha256 } => kind is Steer && *payload_sha256 == observed,
        _ => false,
    };
    assert(exact); // checks operation_payload_projection with agent_operation_kind_client::check_operation_payload_projection in agent_operation_admission::payload_constructors_keep_the_original_utf8_digest
}

} // verus!
