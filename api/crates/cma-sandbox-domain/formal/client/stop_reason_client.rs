use cma_sandbox_domain::store::AgentStopReason;
use vstd::prelude::*;

verus! {

pub fn check_stop_reasons(reason: AgentStopReason) {
    let retired = AgentStopReason::SandboxRetired.as_str();
    assert(retired@ == "sandbox_retired"@); // checks stop_reason_rule with stop_reason_client::check_stop_reasons in store_cases::stop_reasons_preserve_their_stored_names
    let binding = AgentStopReason::BindingRetired.as_str();
    assert(binding@ == "binding_retired"@);
    let current = reason.as_str();
    assert(current@ == "owner"@ <==> reason is Owner);
    assert(current@ == "operator"@ <==> reason is Operator);
    assert(current@ == "runtime_lost"@ <==> reason is RuntimeLost);
    assert(current@ == "failed"@ <==> reason is Failed);
}

}
