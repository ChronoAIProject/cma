use cma_sandbox_domain::agent_operation::terminal_delivery::{
    record_operation_terminal_delivery, record_retired_prompt_failure, OperationTerminalDisposition,
};
use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationFailure};
use cma_sandbox_domain::SandboxModelError;
use cma_types::clock::checked::timestamp;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_operation_terminal_delivery(
    mut state: AgentOperationDelivery,
    mut failed_at: Option<String>,
    mut failure: Option<AgentOperationFailure>,
    disposition: OperationTerminalDisposition,
    observed: AgentOperationFailure,
) {
    let ghost prior = (state, failed_at, failure);
    let ghost recorded = observed;
    let outcome = record_operation_terminal_delivery(
        disposition, &mut state, &mut failed_at, &mut failure, observed,
    );
    let ghost preserves = if prior.0 is DispatchFenced || (prior.0 is RecoveryRequired && disposition is RuntimeLost) {
        &&& outcome == Ok::<(), SandboxModelError>(())
        &&& state == match disposition {
            OperationTerminalDisposition::PreWriteFailed => AgentOperationDelivery::PreWriteFailed,
            OperationTerminalDisposition::RecoveryRequired => AgentOperationDelivery::RecoveryRequired,
            OperationTerminalDisposition::RuntimeLost => AgentOperationDelivery::RuntimeLost,
        }
        &&& failed_at is Some && failed_at->0@ == recorded.occurred_at@
        &&& failure == Some(recorded)
    } else {
        &&& (state, failed_at, failure) == prior
        &&& outcome == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation.state" })
    };
    assert(preserves); // checks operation_terminal_delivery_rule with agent_operation_terminal_delivery_client::check_operation_terminal_delivery in agent_operation_delivery::operation_terminal_delivery_preserves_original_failure_and_refusals
}

pub fn check_retired_prompt_failure_publication(
    mut state: AgentOperationDelivery,
    mut failed_at: Option<String>,
    mut failure: Option<AgentOperationFailure>,
    at: String,
) {
    let ghost before = failure;
    let ghost original_time = at@;
    let outcome = record_retired_prompt_failure(&mut state, &mut failed_at, &mut failure, at);
    let ghost code = "input_not_written"@;
    let ghost detail = "the retired conversation link refused this prompt before writing it"@;
    proof {
        reveal_strlit("input_not_written");
        vstd::string::is_ascii_spec_bytes("input_not_written");
        assert(!code[0].is_whitespace());
        reveal_strlit("the retired conversation link refused this prompt before writing it");
        vstd::string::is_ascii_spec_bytes("the retired conversation link refused this prompt before writing it");
        assert(!detail[0].is_whitespace());
    }
    let ghost exact = state is PreWriteFailed && failed_at is Some && failed_at->0@ == original_time
        && if timestamp(encode_utf8(original_time), None) {
            &&& failure == before
            &&& match outcome {
                Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.operation.failure"@,
                _ => false,
            }
        } else {
            &&& outcome == Ok::<(), SandboxModelError>(())
            &&& failure is Some
            &&& failure->0.code@ == code
            &&& failure->0.detail@ == detail
            &&& failure->0.occurred_at@ == original_time
        };
    assert(exact); // checks retired_prompt_failure_publication_rule with agent_operation_terminal_delivery_client::check_retired_prompt_failure_publication in agent_operation_delivery::retired_prompt_recovery_requires_exact_evidence
}

} // verus!
