verus! {

pub open spec fn sandbox_label(status: SandboxStatus) -> &'static str {
    match status {
        SandboxStatus::Provisioning => "provisioning",
        SandboxStatus::Active => "active",
        SandboxStatus::Pausing => "pausing",
        SandboxStatus::Paused => "paused",
        SandboxStatus::Reviving => "reviving",
        SandboxStatus::Rotating => "rotating",
        SandboxStatus::Retiring => "retiring",
        SandboxStatus::Failed => "failed",
        SandboxStatus::Retired => "retired",
    }
}

pub open spec fn workspace_label(status: WorkspaceStatus) -> &'static str {
    match status {
        WorkspaceStatus::Preparing => "preparing",
        WorkspaceStatus::Ready => "ready",
        WorkspaceStatus::Removing => "removing",
        WorkspaceStatus::Failed => "failed",
        WorkspaceStatus::Removed => "removed",
    }
}

pub open spec fn worktree_label(status: WorktreeStatus) -> &'static str {
    match status {
        WorktreeStatus::Creating => "creating",
        WorktreeStatus::Ready => "ready",
        WorktreeStatus::Failed => "failed",
        WorktreeStatus::Removing => "removing",
        WorktreeStatus::Removed => "removed",
    }
}

pub open spec fn agent_label(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Starting => "starting",
        AgentStatus::Ready => "ready",
        AgentStatus::Working => "working",
        AgentStatus::WaitingApproval => "waiting_approval",
        AgentStatus::Paused => "paused",
        AgentStatus::Stopping => "stopping",
        AgentStatus::Stopped => "stopped",
        AgentStatus::Restarting => "restarting",
        AgentStatus::Deleting => "deleting",
        AgentStatus::Failed => "failed",
        AgentStatus::Deleted => "deleted",
    }
}

pub open spec fn sandbox_status_place(status: SandboxStatus) -> int {
    match status {
        SandboxStatus::Provisioning => 0,
        SandboxStatus::Active => 1,
        SandboxStatus::Pausing => 2,
        SandboxStatus::Paused => 3,
        SandboxStatus::Reviving => 4,
        SandboxStatus::Rotating => 5,
        SandboxStatus::Retiring => 6,
        SandboxStatus::Failed => 7,
        SandboxStatus::Retired => 8,
    }
}

pub open spec fn sandbox_status_form_rule(status: SandboxStatus, form: (u32, &str)) -> bool {
    &&& form.0 == sandbox_status_place(status)
    &&& form.1@ == sandbox_label(status)@
}

pub open spec fn sandbox_status_at_place(place: u32, result: Option<SandboxStatus>) -> bool {
    match result {
        Some(status) => place == sandbox_status_place(status),
        None => place >= 9,
    }
}

pub open spec fn sandbox_status_tag(status: SandboxStatus, tag: &str) -> bool {
    tag@ == sandbox_label(status)@
}

pub open spec fn sandbox_status_name(status: SandboxStatus, tag: &str) -> bool {
    tag@ == sandbox_label(status)@
}

pub open spec fn workspace_status_tag(status: WorkspaceStatus, tag: &str) -> bool {
    tag@ == workspace_label(status)@
}

pub open spec fn workspace_status_name(status: WorkspaceStatus, tag: &str) -> bool {
    tag@ == workspace_label(status)@
}

pub open spec fn worktree_status_name(status: WorktreeStatus, tag: &str) -> bool {
    tag@ == worktree_label(status)@
}

pub open spec fn agent_status_tag(status: AgentStatus, tag: &str) -> bool {
    tag@ == agent_label(status)@
}

pub open spec fn agent_status_name(status: AgentStatus, tag: &str) -> bool {
    tag@ == agent_label(status)@
}

pub open spec fn sandbox_accepts_work(status: SandboxStatus, allowed: bool) -> bool {
    allowed == (status is Active)
}

pub open spec fn sandbox_terminal(status: SandboxStatus, terminal: bool) -> bool {
    terminal == (status is Retired)
}

pub open spec fn workspace_terminal(status: WorkspaceStatus, terminal: bool) -> bool {
    terminal == (status is Removed)
}

pub open spec fn agent_live(status: AgentStatus, live: bool) -> bool {
    live == (status is Starting || status is Ready || status is Working
        || status is WaitingApproval || status is Paused)
}

pub open spec fn agent_terminal(status: AgentStatus, terminal: bool) -> bool {
    terminal == (status is Deleted)
}

// The incoming edges specify the graph independently of the executable's
// outgoing groups. Singleton states with no incoming edges are explicit.
pub open spec fn sandbox_edge(from: SandboxStatus, to: SandboxStatus) -> bool {
    match to {
        SandboxStatus::Provisioning => false,
        SandboxStatus::Active => from is Provisioning || from is Pausing || from is Reviving || from is Rotating,
        SandboxStatus::Pausing => from is Active || from is Reviving || from is Rotating,
        SandboxStatus::Paused => from is Pausing || from is Reviving || from is Rotating,
        SandboxStatus::Reviving => from is Provisioning || from is Active || from is Pausing || from is Paused,
        SandboxStatus::Rotating => from is Active,
        SandboxStatus::Retiring => !(from is Retiring || from is Retired),
        SandboxStatus::Failed => !(from is Failed || from is Retired),
        SandboxStatus::Retired => from is Retiring,
    }
}

pub open spec fn workspace_edge(from: WorkspaceStatus, to: WorkspaceStatus) -> bool {
    match to {
        WorkspaceStatus::Preparing => false,
        WorkspaceStatus::Ready => from is Preparing,
        WorkspaceStatus::Removing => from is Preparing || from is Ready || from is Failed,
        WorkspaceStatus::Failed => from is Preparing || from is Removing,
        WorkspaceStatus::Removed => from is Removing,
    }
}

pub open spec fn worktree_edge(from: WorktreeStatus, to: WorktreeStatus) -> bool {
    match to {
        WorktreeStatus::Creating => false,
        WorktreeStatus::Ready | WorktreeStatus::Failed => from is Creating,
        WorktreeStatus::Removing => from is Ready || from is Failed,
        WorktreeStatus::Removed => from is Removing,
    }
}

pub open spec fn agent_edge(from: AgentStatus, to: AgentStatus) -> bool {
    match to {
        AgentStatus::Starting => false,
        AgentStatus::Ready => from is Starting || from is Working || from is WaitingApproval
            || from is Paused || from is Restarting,
        AgentStatus::Working => from is Ready || from is WaitingApproval,
        AgentStatus::WaitingApproval => from is Working,
        AgentStatus::Paused => from is Ready || from is Working || from is WaitingApproval,
        AgentStatus::Stopping => from is Starting || from is Ready || from is Working
            || from is WaitingApproval || from is Paused,
        AgentStatus::Stopped => from is Starting || from is Ready || from is Working
            || from is WaitingApproval || from is Paused || from is Stopping || from is Restarting,
        AgentStatus::Restarting => from is Stopped,
        AgentStatus::Deleting => from is Starting || from is Paused || from is Stopping
            || from is Stopped || from is Restarting || from is Failed,
        AgentStatus::Failed => from is Starting,
        AgentStatus::Deleted => from is Stopped || from is Deleting || from is Failed,
    }
}

pub open spec fn transition_refusal(error: SandboxModelError, kind: &str, source: &str, target: &str) -> bool {
    match error {
        SandboxModelError::InvalidTransition { resource, from, to } =>
            resource@ == kind@ && from@ == source@ && to@ == target@,
        _ => false,
    }
}

pub open spec fn sandbox_transition_result(from: SandboxStatus, to: SandboxStatus, result: Result<SandboxStatus, SandboxModelError>) -> bool {
    match result {
        Ok(next) => sandbox_edge(from, to) && next == to,
        Err(error) => !sandbox_edge(from, to) && transition_refusal(error, "sandbox", sandbox_label(from), sandbox_label(to)),
    }
}

pub open spec fn workspace_transition_result(from: WorkspaceStatus, to: WorkspaceStatus, result: Result<WorkspaceStatus, SandboxModelError>) -> bool {
    match result {
        Ok(next) => workspace_edge(from, to) && next == to,
        Err(error) => !workspace_edge(from, to) && transition_refusal(error, "workspace", workspace_label(from), workspace_label(to)),
    }
}

pub open spec fn worktree_transition_result(from: WorktreeStatus, to: WorktreeStatus, result: Result<WorktreeStatus, SandboxModelError>) -> bool {
    match result {
        Ok(next) => worktree_edge(from, to) && next == to,
        Err(error) => !worktree_edge(from, to) && transition_refusal(error, "worktree", worktree_label(from), worktree_label(to)),
    }
}

pub open spec fn agent_transition_result(from: AgentStatus, to: AgentStatus, result: Result<AgentStatus, SandboxModelError>) -> bool {
    match result {
        Ok(next) => agent_edge(from, to) && next == to,
        Err(error) => !agent_edge(from, to) && transition_refusal(error, "agent", agent_label(from), agent_label(to)),
    }
}

pub open spec fn sandbox_update_refusal(status: SandboxStatus, result: Option<&str>) -> bool {
    match result {
        None => status is Active || status is Paused,
        Some(reason) => match status {
            SandboxStatus::Active | SandboxStatus::Paused => false,
            SandboxStatus::Provisioning => reason@ == "Runtime updates are unavailable while the Sandbox is provisioning."@,
            SandboxStatus::Pausing => reason@ == "Runtime updates are unavailable while the Sandbox is pausing."@,
            SandboxStatus::Reviving => reason@ == "Runtime updates are unavailable while the Sandbox is resuming."@,
            SandboxStatus::Rotating => reason@ == "Runtime updates are unavailable during Sandbox runtime rotation."@,
            SandboxStatus::Retiring => reason@ == "The Sandbox is retiring. Runtime updates are unavailable."@,
            SandboxStatus::Failed => reason@ == "Runtime updates are blocked by the Sandbox failure. Open Technical details for the reported failure."@,
            SandboxStatus::Retired => reason@ == "The Sandbox is retired. Runtime updates are unavailable."@,
        },
    }
}

}
