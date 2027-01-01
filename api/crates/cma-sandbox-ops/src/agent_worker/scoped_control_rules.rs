#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scoped_control_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentControlLineage<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub status: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentControlKind {
    Stop,
    Restart,
    Delete,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopDeleteParent {
    Dispatch,
    Superseded,
    AwaitQuiescence,
}

// Rule — CLAUDE.md §5, The database is the only authority. The numbered
// control must still own the Agent and the operation's original parent lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_agent_control_claim_rule(current, claim, operation, result)))]
pub fn scoped_agent_control_claim_matches(
    current: AgentControlLineage<'_>,
    claim: AgentControlLineage<'_>,
    operation: AgentControlKind,
) -> bool {
    let expected_status = match operation {
        AgentControlKind::Stop => "stopping",
        AgentControlKind::Restart => "restarting",
        AgentControlKind::Delete => "deleting",
        AgentControlKind::Other => return false,
    };
    current.owner == claim.owner
        && current.sandbox == claim.sandbox
        && current.workspace == claim.workspace
        && current.worktree == claim.worktree
        && current.status == claim.status
        && current.status == expected_status
}

// Rule — CLAUDE.md §5, The database is the only authority. An executing
// Stop or Delete can address only the admitted Agent slot and current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_agent_control_slot_rule(slot, agent, operation_fence, evidence_fence, executing, result)))]
pub fn scoped_agent_control_slot_matches(
    slot: &str,
    agent: &str,
    operation_fence: u64,
    evidence_fence: u64,
    executing: bool,
) -> bool {
    slot == agent && operation_fence == evidence_fence && executing
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Stop may finish
// a ready or removing Workspace under an Active or Provisioning Sandbox.
// Delete dispatch requires an Active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_agent_control_parent_rule(operation, workspace, sandbox, result)))]
pub fn stop_delete_parent_action(
    operation: AgentControlKind,
    workspace: &str,
    sandbox: &str,
) -> StopDeleteParent {
    match operation {
        AgentControlKind::Stop if workspace != "ready" && workspace != "removing" => {
            StopDeleteParent::Superseded
        }
        AgentControlKind::Stop if sandbox == "active" || sandbox == "provisioning" => {
            StopDeleteParent::Dispatch
        }
        AgentControlKind::Delete if sandbox == "active" => StopDeleteParent::Dispatch,
        _ => StopDeleteParent::AwaitQuiescence,
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Within the initial
// tracked Stop window use the admitted absolute deadline. Finality after that
// window, and untracked effects, use the confirmed receiver custody deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_agent_control_cutoff_rule(has_tracking, now_ms, operation_deadline_ms, custody_deadline_ms, result)))]
pub fn stop_delete_cutoff(
    has_tracking: bool,
    now_ms: i64,
    operation_deadline_ms: i64,
    custody_deadline_ms: i64,
) -> i64 {
    if has_tracking && now_ms < operation_deadline_ms {
        operation_deadline_ms
    } else {
        custody_deadline_ms
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentControlTarget<'a> {
    pub runtime: &'a str,
    pub boot: &'a str,
    pub generation: u64,
    pub workspace_name: &'a str,
    pub worktree_name: &'a str,
    pub agent: &'a str,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentControlContext<'a> {
    pub runtime: Option<(&'a str, Option<&'a str>, Option<u64>)>,
    pub workspace_name: &'a str,
    pub worktree_name: &'a str,
    pub agent: Option<&'a str>,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Stop and Delete
// may address only the retained runtime and the Agent's admitted worktree slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_agent_control_context_rule(target, observed, result)))]
pub fn scoped_agent_control_context_matches(
    target: AgentControlTarget<'_>,
    observed: AgentControlContext<'_>,
) -> bool {
    let Some((runtime, boot, generation)) = observed.runtime else {
        return false;
    };
    observed.workspace_name == target.workspace_name
        && observed.worktree_name == target.worktree_name
        && observed.agent == Some(target.agent)
        && runtime == target.runtime
        && boot == Some(target.boot)
        && generation == Some(target.generation)
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Missing or changed
// Home proof cannot authorize Stop or Delete on a retained runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_agent_control_home_rule(expected, observed, result)))]
pub fn scoped_agent_control_home_matches(expected: &str, observed: Option<&str>) -> bool {
    observed == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentControlBinding {
    Refused,
    ReadHome,
    Matched,
}

// Rule — A current runtime and worktree must match before reading the retained Home. Only the exact Home completes admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_control_binding_rule(target, observed, expected_home, home, result)))]
pub fn scoped_control_binding(
    target: &AgentControlTarget<'_>,
    observed: &AgentControlContext<'_>,
    expected_home: &str,
    home: Option<Option<&str>>,
) -> AgentControlBinding {
    if !scoped_agent_control_context_matches(*target, *observed) {
        return AgentControlBinding::Refused;
    }
    match home {
        None => AgentControlBinding::ReadHome,
        Some(home) if scoped_agent_control_home_matches(expected_home, home) => {
            AgentControlBinding::Matched
        }
        Some(_) => AgentControlBinding::Refused,
    }
}
/// Bind the scoped Agent's original runtime and Home before Stop or Delete.

// formal: blocked — Read the Home identity only after the original runtime and worktree match. | Home attachment observation | scoped_control_binding | scoped_agent_control::binding_requires_runtime_then_original_home
pub fn scoped_control_retained_binding(
    target: &AgentControlTarget<'_>,
    observed: &AgentControlContext<'_>,
    expected_home: &str,
    read_home: impl FnOnce() -> Option<String>,
) -> bool {
    if scoped_control_binding(target, observed, expected_home, None)
        != AgentControlBinding::ReadHome
    {
        return false;
    }
    let home = read_home();
    scoped_control_binding(target, observed, expected_home, Some(home.as_deref()))
        == AgentControlBinding::Matched
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopedAgentControlRoute {
    StopOrDelete,
    ExistingRestartRollback,
    ReadRestartClock,
    ReserveRestartRollback,
    Restart,
}

// Rule — An existing Restart rollback needs no clock. A fresh Restart reserves rollback at its original cutoff, including equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_restart_route_rule(kind, phase, now, deadline, headroom, result)))]
pub fn scoped_restart_route(
    kind: cma_sandbox_domain::lease::MajorOpKind,
    phase: cma_sandbox_domain::lease::OpExecPhase,
    now: Option<i64>,
    deadline: i64,
    headroom: i64,
) -> ScopedAgentControlRoute {
    if !matches!(kind, cma_sandbox_domain::lease::MajorOpKind::RestartAgent) {
        return ScopedAgentControlRoute::StopOrDelete;
    }
    if matches!(
        phase,
        cma_sandbox_domain::lease::OpExecPhase::FencingRollback
    ) {
        return ScopedAgentControlRoute::ExistingRestartRollback;
    }
    match now {
        None => ScopedAgentControlRoute::ReadRestartClock,
        Some(now) if now >= super::restart_rules::restart_cutoff_ms(deadline, headroom) => {
            ScopedAgentControlRoute::ReserveRestartRollback
        }
        Some(_) => ScopedAgentControlRoute::Restart,
    }
}
