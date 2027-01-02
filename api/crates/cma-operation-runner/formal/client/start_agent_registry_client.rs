use cma_operation_runner::fenced_timeout::start_agent_registry::registry_owner_for_target;
use vstd::prelude::*;

verus! {

pub fn check_registry_owner_for_target() {
    let owner = 7u8;
    proof! {
        reveal_strlit("agent-original");
        reveal_strlit("agent-replacement");
        assert("agent-original"@ != "agent-replacement"@);
    }
    let exact = registry_owner_for_target(true, "agent-original", Some(("agent-original", &owner)));
    let unconfigured = registry_owner_for_target(false, "agent-original", Some(("agent-original", &owner)));
    let foreign = registry_owner_for_target(true, "agent-replacement", Some(("agent-original", &owner)));
    let absent = registry_owner_for_target::<u8>(true, "agent-original", None);
    let ghost kept = exact == Some(&owner) && unconfigured is None && foreign is None && absent is None;
    assert(kept); // checks registry_owner_for_target_result with start_agent_registry_client::check_registry_owner_for_target in start_agent_registry::registry_resolve_keeps_only_the_configured_exact_task_owner
}

}
