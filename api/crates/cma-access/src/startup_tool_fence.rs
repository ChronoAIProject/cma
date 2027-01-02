//! Select the original time-sensitive startup fence observation.

use crate::agent_tool_authority::AgentToolWorktree;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_tool_fence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StartupToolFence<'a> {
    Worktree(AgentToolWorktree),
    Credential {
        ready_at: Option<&'a str>,
        conversation: Option<&'a str>,
    },
}

/// Rule — Read the live fence for a creating checkout or for a credential
/// check before either Ready evidence or a conversation has been published.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures startup_tool_fence_result(observation, read),
))]
pub fn startup_tool_fence_requested(observation: StartupToolFence<'_>) -> bool {
    match observation {
        StartupToolFence::Worktree(worktree) => {
            matches!(worktree, AgentToolWorktree::NeedsLiveStartFence)
        }
        StartupToolFence::Credential {
            ready_at,
            conversation,
        } => ready_at.is_none() && conversation.is_none(),
    }
}
