use cma_core_store::agent_commands::lane_settlement_rules::allows_destructive_settlement;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use vstd::prelude::*;

verus! {

pub fn require_original_operation_and_status(
    requested: &str, retained: &str, kind: MajorOpKind, status: AgentStatus,
) {
    proof {
        reveal_strlit("retire-1");
        reveal_strlit("stop-1");
        reveal_strlit("delete-1");
        reveal_strlit("delete-2");
        reveal_strlit("");
    }
    let actual = allows_destructive_settlement(requested, retained, kind, status);
    let retiring = allows_destructive_settlement("retire-1", "retire-1", MajorOpKind::RetireSandbox, AgentStatus::Deleting);
    let stopped = allows_destructive_settlement("stop-1", "stop-1", MajorOpKind::StopAgent, AgentStatus::Stopped);
    let wrong_status = allows_destructive_settlement("stop-1", "stop-1", MajorOpKind::StopAgent, AgentStatus::Deleting);
    let wrong_operation = allows_destructive_settlement("delete-1", "delete-2", MajorOpKind::DeleteAgent, AgentStatus::Deleted);
    let no_operation = allows_destructive_settlement("", "", MajorOpKind::RemoveWorkspace, AgentStatus::Deleting);
    assert(retiring && stopped && !wrong_status && !wrong_operation && !no_operation); // checks destructive_lane_settlement_rule with require_original_operation_and_status in lane_settlement::destructive_settlement_requires_the_original_operation_and_status
    assert(actual ==> requested@ == retained@ && requested@.len() != 0);
}

}
