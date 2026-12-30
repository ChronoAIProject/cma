use cma_sandbox_domain::agent_connection_rules::{reconnect_custody, reconnect_incarnation};
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::AgentStopReason;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_reconnect_incarnation(identity: &str, generation: u64) {
    let observed = reconnect_incarnation(Some(identity), Some(generation));
    assert(observed is Some ==> observed->Some_0.1 == generation && generation > 0); // checks reconnect_incarnation_rule with agent_connection_rules_client::check_reconnect_incarnation in agent_connection_rules::reconnect_uses_original_identity_and_custody
    assert(observed is Some ==> observed->Some_0.0@ == identity@ && identity.spec_bytes().len() <= 512);
    let rejected = reconnect_incarnation(Some("c"), Some(0));
    assert(rejected is None);
    let accepted = reconnect_incarnation(Some("c"), Some(1));
    proof {
        reveal_strlit("c");
        assert("c"@[0] == 'c');
        vstd::string::is_ascii_spec_bytes("c");
    }
    assert(accepted == Some(("c", 1u64)));
}

pub fn check_reconnect_custody(lease: &ActiveOpLease, fence: u64) {
    let accepted = reconnect_custody(AgentStatus::Working, None, Some(lease), fence);
    let held = lease.observe();
    assert(accepted == (held.kind is Turn && held.phase is Executing && held.fence == fence)); // checks reconnect_custody_rule with agent_connection_rules_client::check_reconnect_custody in agent_connection_rules::reconnect_uses_original_identity_and_custody
    let idle = reconnect_custody(AgentStatus::Ready, None, None, 0);
    assert(idle);
    let stopped = reconnect_custody(AgentStatus::Ready, Some(&AgentStopReason::Owner), None, 0);
    assert(!stopped);
    let starting = reconnect_custody(AgentStatus::Starting, None, None, 0);
    assert(!starting);
}

}
