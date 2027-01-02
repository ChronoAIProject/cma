use cma_operation_runner::fenced_timeout::restart_custody_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_restart_source() {
    proof {
        reveal_strlit("restart");
        reveal_strlit("stop");
    }
    let current = RestartSource {
        agent: "agent", workspace: "workspace", worktree: "tree", sandbox: "sandbox",
        conversation: Some("conversation"), revision: 5, generation: Some(7),
        operation: "restart", original_fence: 11, write_fence: 13,
    };
    let accepted = RestartAcceptance {
        agent: "agent", worktree: "tree", operation: "restart", revision: 4,
        next_incarnation: 8, conversation: "conversation", predecessor: "stop",
        stop_agent: "agent", stop_workspace: "workspace", stop_operation: "stop", stop_fence: 10,
        stopped_runtime: RestartRuntime { sandbox: "sandbox", generation: 3, home: "home", boot: "boot" },
        qualified_runtime: None,
    };
    let reused = restart_source_matches(current, RestartAcceptance { stop_fence: 11, ..accepted });
    assert(!reused); // checks restart_source_result with restart_custody_client::check_restart_source in fenced_timeout::restart_custody::restart_requires_the_exact_predecessor
    let valid = restart_source_matches(current, accepted);
    assert(valid);
    let foreign = restart_source_matches(current, RestartAcceptance {
        qualified_runtime: Some(RestartRuntime { generation: 4, ..accepted.stopped_runtime }), ..accepted
    });
    assert(!foreign);
}

pub fn check_restart_dispatch_fence() {
    let takeover = restart_dispatch_fence(11, 13, 12, 11);
    assert(takeover == Some(13)); // checks restart_dispatch_fence_result with restart_custody_client::check_restart_dispatch_fence in fenced_timeout::restart_custody::restart_takeover_retains_origin
    let future = restart_dispatch_fence(11, 13, 14, 11);
    assert(future is None);
    let changed = restart_dispatch_fence(11, 13, 12, 12);
    assert(changed is None);
}

pub fn check_restart_rollback_fence() {
    let successor = restart_rollback_fence(13);
    assert(successor == Some(14)); // checks restart_rollback_fence_result with restart_custody_client::check_restart_rollback_fence in fenced_timeout::restart_custody::restart_rollback_uses_the_immediate_successor
    let exhausted = restart_rollback_fence(u64::MAX);
    assert(exhausted is None);
}

}
