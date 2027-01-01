use cma_sandbox_domain::idle_evidence::children::*;
use cma_sandbox_domain::inactivity::quiet::time_of;
use cma_sandbox_domain::inactivity::InactivityPauseRefusal;
use vstd::prelude::*;

verus! {

pub fn check_idle_time(at: &str, unread: &str)
    requires time_of(at@) == Some(100u64), time_of(unread@) is None,
{
    let old = idle_time_refusal(at, 111, 10, InactivityPauseRefusal::RecentAgentActivity);
    let recent = idle_time_refusal(at, 110, 10, InactivityPauseRefusal::RecentAgentActivity);
    let invalid = idle_time_refusal(unread, 111, 10, InactivityPauseRefusal::RecentAgentActivity);
    let ghost exact = old is None && recent == Some(InactivityPauseRefusal::RecentAgentActivity)
        && invalid == Some(InactivityPauseRefusal::InvalidActivityTime);
    assert(exact); // checks idle_time_rule with idle_sandbox_client::check_idle_time in idle_sandbox::a_time_is_old_enough_or_refused
}

pub fn check_idle_parent(parent: IdleParent<'_>)
    requires
        time_of(parent.created_at@) == Some(100u64), time_of(parent.last_activity_at@) == Some(200u64), parent.runtime is None,
{
    let recent = idle_parent_refusal(parent, 210, 10);
    let unbound = idle_parent_refusal(parent, 211, 10);
    let ghost exact = recent == Some(InactivityPauseRefusal::RecentSandboxActivity)
        && unbound == Some(InactivityPauseRefusal::InvalidRuntime);
    assert(exact); // checks idle_parent_rule with idle_sandbox_client::check_idle_parent in idle_sandbox::the_sandbox_itself_is_checked_first
}

/// A stopped Agent of this Sandbox without open turns or messages, last changed at second 100.
pub open spec fn finished_child(parent: IdleParent<'_>, agent: IdleAgent<'_, u64>) -> bool {
    &&& agent.sandbox@ == parent.sandbox@ && agent.owner@ == parent.owner@ && agent.status is Stopped
    &&& agent.settled && agent.active_turn is None && agent.queued == 0 && time_of(agent.updated_at@) == Some(100u64)
}

pub fn check_idle_agent(parent: IdleParent<'_>, ended: &IdleAgent<'_, u64>, leased: &IdleAgent<'_, u64>)
    requires
        finished_child(parent, *ended), ended.lease is None,
        finished_child(parent, *leased), leased.lease is Some,
{
    let old = idle_agent_refusal(parent, ended, 111, 10);
    let recent = idle_agent_refusal(parent, ended, 110, 10);
    let busy = idle_agent_refusal(parent, leased, 111, 10);
    let ghost exact = old is None && recent == Some(InactivityPauseRefusal::RecentAgentActivity)
        && busy == Some(InactivityPauseRefusal::PendingAgentWork);
    assert(exact); // checks retained_agent_idle_rule with idle_sandbox_client::check_idle_agent in idle_sandbox::a_retained_agent_is_finished_and_old
}

pub open spec fn removed_child(parent: IdleParent<'_>, workspace: IdleWorkspace<'_>) -> bool {
    &&& workspace.sandbox@ == parent.sandbox@ && workspace.owner@ == parent.owner@ && workspace.status is Removed
    &&& workspace.settled && time_of(workspace.created_at@) == Some(50u64) && workspace.ready_at is None
}

pub fn check_idle_workspace(parent: IdleParent<'_>, removed: &IdleWorkspace<'_>, undated: &IdleWorkspace<'_>)
    requires
        removed_child(parent, *removed), removed.removed_at is Some, time_of(removed.removed_at->0@) == Some(100u64),
        removed_child(parent, *undated), undated.removed_at is None,
{
    let old = idle_workspace_refusal(parent, removed, 111, 10);
    let recent = idle_workspace_refusal(parent, removed, 110, 10);
    let missing = idle_workspace_refusal(parent, undated, 111, 10);
    let ghost exact = old is None && recent == Some(InactivityPauseRefusal::RecentWorkspaceActivity)
        && missing == Some(InactivityPauseRefusal::InvalidActivityTime);
    assert(exact); // checks idle_workspace_rule with idle_sandbox_client::check_idle_workspace in idle_sandbox::a_retained_workspace_is_settled_and_old
}

pub open spec fn quiet_parent(parent: IdleParent<'_>) -> bool {
    &&& time_of(parent.created_at@) == Some(10u64) && time_of(parent.last_activity_at@) == Some(20u64)
    &&& parent.runtime is Some && time_of(parent.runtime->0.bound_at@) == Some(30u64)
}

pub fn check_agentless_idle(
    parent: IdleParent<'_>, observed: &str, agents: &[IdleAgent<'_, u64>],
    none: &[IdleWorkspace<'_>], foreign: &[IdleWorkspace<'_>],
)
    requires
        quiet_parent(parent), time_of(observed@) == Some(1_000u64),
        agents@.len() == 1, finished_child(parent, agents@[0]), agents@[0].lease is None,
        none@.len() == 0, foreign@.len() == 1, foreign@[0].owner@ != parent.owner@,
{
    let idle = first_idle_refusal(parent, agents, none, observed, 10);
    let refused = first_idle_refusal(parent, agents, foreign, observed, 10);
    proof {
        assert(agent_idle_refusal(parent, agents@[0], 1_000, 10) is None);
        assert(workspace_idle_refusal(parent, foreign@[0], 1_000, 10) == Some(InactivityPauseRefusal::InvalidStoredEvidence));
    }
    let ghost exact = idle is None && refused == Some(InactivityPauseRefusal::InvalidStoredEvidence);
    assert(exact); // checks agentless_idle_rule with idle_sandbox_client::check_agentless_idle in idle_sandbox::the_first_child_with_a_reason_decides
}

} // verus!
