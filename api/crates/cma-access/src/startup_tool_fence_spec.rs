verus! {

pub open spec fn startup_tool_fence_result(observation: StartupToolFence<'_>, read: bool) -> bool {
    let creating = observation matches StartupToolFence::Worktree(AgentToolWorktree::NeedsLiveStartFence);
    let enrolling = observation matches StartupToolFence::Credential { ready_at, conversation }
        && ready_at is None && conversation is None;
    read <==> creating || enrolling
}

}
