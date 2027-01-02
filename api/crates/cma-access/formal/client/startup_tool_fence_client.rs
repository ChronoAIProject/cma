use cma_access::agent_tool_authority::AgentToolWorktree;
use cma_access::startup_tool_fence::{startup_tool_fence_requested, StartupToolFence};
use vstd::prelude::*;

verus! {

pub fn check_startup_tool_fence() {
    let creating = startup_tool_fence_requested(StartupToolFence::Worktree(AgentToolWorktree::NeedsLiveStartFence));
    let ready = startup_tool_fence_requested(StartupToolFence::Worktree(AgentToolWorktree::Ready));
    let unavailable = startup_tool_fence_requested(StartupToolFence::Worktree(AgentToolWorktree::Unavailable));
    let first = startup_tool_fence_requested(StartupToolFence::Credential {
        ready_at: None, conversation: None,
    });
    let formerly_ready = startup_tool_fence_requested(StartupToolFence::Credential {
        ready_at: Some("ready"), conversation: None,
    });
    let appeared = startup_tool_fence_requested(StartupToolFence::Credential {
        ready_at: None, conversation: Some("conversation"),
    });
    assert(creating && !ready && !unavailable && first && !formerly_ready);
    assert(!appeared); // checks startup_tool_fence_result with startup_tool_fence_client::check_startup_tool_fence in startup_tool_fence::startup_fence_reads_only_creating_worktree_or_unpublished_credential
}

}
