use cma_access::agent_tool_authority::AgentToolWorktree;
use cma_access::startup_tool_fence::{startup_tool_fence_requested, StartupToolFence};

#[test]
fn startup_fence_reads_only_creating_worktree_or_unpublished_credential() {
    for (worktree, read) in [
        (AgentToolWorktree::NeedsLiveStartFence, true),
        (AgentToolWorktree::Ready, false),
        (AgentToolWorktree::Unavailable, false),
    ] {
        assert_eq!(
            startup_tool_fence_requested(StartupToolFence::Worktree(worktree)),
            read,
        );
    }
    for (ready_at, conversation, read) in [
        (None, None, true),
        (Some("ready"), None, false),
        (None, Some("conversation"), false),
        (Some("ready"), Some("conversation"), false),
    ] {
        assert_eq!(
            startup_tool_fence_requested(StartupToolFence::Credential {
                ready_at,
                conversation,
            }),
            read,
        );
    }
}
