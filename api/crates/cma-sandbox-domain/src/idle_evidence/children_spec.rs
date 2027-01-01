use crate::inactivity::quiet::passed;
use crate::inactivity::quiet::time_of;

verus! {

pub open spec fn time_refusal(
    at: Seq<char>, now: u64, threshold: u64, recent: InactivityPauseRefusal,
) -> Option<InactivityPauseRefusal> {
    if time_of(at) is None {
        Some(InactivityPauseRefusal::InvalidActivityTime)
    } else if passed(now, time_of(at), threshold) {
        None
    } else {
        Some(recent)
    }
}

pub open spec fn idle_time_rule(
    at: &str, now: u64, threshold: u64, recent: InactivityPauseRefusal, refusal: Option<InactivityPauseRefusal>,
) -> bool {
    refusal == time_refusal(at@, now, threshold, recent)
}

pub open spec fn parent_idle_refusal(parent: IdleParent<'_>, now: u64, threshold: u64) -> Option<InactivityPauseRefusal> {
    let recent = InactivityPauseRefusal::RecentSandboxActivity;
    let created = time_refusal(parent.created_at@, now, threshold, recent);
    let active = time_refusal(parent.last_activity_at@, now, threshold, recent);
    if created is Some {
        created
    } else if active is Some {
        active
    } else if parent.runtime is None {
        Some(InactivityPauseRefusal::InvalidRuntime)
    } else {
        time_refusal(parent.runtime->0.bound_at@, now, threshold, InactivityPauseRefusal::RecentRuntimeActivity)
    }
}

pub open spec fn idle_parent_rule(
    parent: IdleParent<'_>, now: u64, threshold: u64, refusal: Option<InactivityPauseRefusal>,
) -> bool {
    refusal == parent_idle_refusal(parent, now, threshold)
}

pub open spec fn agent_idle_refusal<Lease>(
    parent: IdleParent<'_>, agent: IdleAgent<'_, Lease>, now: u64, threshold: u64,
) -> Option<InactivityPauseRefusal> {
    let live = agent.status is Starting || agent.status is Ready || agent.status is Working
        || agent.status is WaitingApproval || agent.status is Paused;
    if agent.sandbox@ != parent.sandbox@ || agent.owner@ != parent.owner@ || live {
        Some(InactivityPauseRefusal::InvalidAgentSet)
    } else if !agent.settled || agent.lease is Some || agent.active_turn is Some || agent.queued > 0 {
        Some(InactivityPauseRefusal::PendingAgentWork)
    } else {
        time_refusal(agent.updated_at@, now, threshold, InactivityPauseRefusal::RecentAgentActivity)
    }
}

pub open spec fn retained_agent_idle_rule<Lease>(
    parent: IdleParent<'_>, agent: &IdleAgent<'_, Lease>, now: u64, threshold: u64,
    refusal: Option<InactivityPauseRefusal>,
) -> bool {
    refusal == agent_idle_refusal(parent, *agent, now, threshold)
}

pub open spec fn workspace_idle_refusal(
    parent: IdleParent<'_>, workspace: IdleWorkspace<'_>, now: u64, threshold: u64,
) -> Option<InactivityPauseRefusal> {
    let recent = InactivityPauseRefusal::RecentWorkspaceActivity;
    let created = time_refusal(workspace.created_at@, now, threshold, recent);
    let last_step = if workspace.status is Ready { workspace.ready_at } else { workspace.removed_at };
    if workspace.sandbox@ != parent.sandbox@ || workspace.owner@ != parent.owner@ {
        Some(InactivityPauseRefusal::InvalidStoredEvidence)
    } else if !workspace.settled || !(workspace.status is Ready || workspace.status is Removed) {
        Some(InactivityPauseRefusal::PendingWorkspaceWork)
    } else if last_step is None {
        Some(InactivityPauseRefusal::InvalidActivityTime)
    } else if created is Some {
        created
    } else {
        time_refusal(last_step->0@, now, threshold, recent)
    }
}

pub open spec fn idle_workspace_rule(
    parent: IdleParent<'_>, workspace: &IdleWorkspace<'_>, now: u64, threshold: u64,
    refusal: Option<InactivityPauseRefusal>,
) -> bool {
    refusal == workspace_idle_refusal(parent, *workspace, now, threshold)
}

pub open spec fn agents_idle<Lease>(
    parent: IdleParent<'_>, agents: Seq<IdleAgent<'_, Lease>>, end: int, now: u64, threshold: u64,
) -> bool {
    forall|i: int| 0 <= i < end ==> agent_idle_refusal(parent, #[trigger] agents[i], now, threshold) is None
}

pub open spec fn workspaces_idle(
    parent: IdleParent<'_>, workspaces: Seq<IdleWorkspace<'_>>, end: int, now: u64, threshold: u64,
) -> bool {
    forall|i: int| 0 <= i < end ==> workspace_idle_refusal(parent, #[trigger] workspaces[i], now, threshold) is None
}

pub open spec fn agentless_idle_rule<Lease>(
    parent: IdleParent<'_>, agents: Seq<IdleAgent<'_, Lease>>, workspaces: Seq<IdleWorkspace<'_>>,
    observed_at: &str, threshold: u64, refusal: Option<InactivityPauseRefusal>,
) -> bool {
    let observed = time_of(observed_at@);
    let now = observed->0;
    let own = parent_idle_refusal(parent, now, threshold);
    let all_agents_idle = agents_idle(parent, agents, agents.len() as int, now, threshold);
    if observed is None {
        refusal == Some(InactivityPauseRefusal::InvalidActivityTime)
    } else if own is Some {
        refusal == own
    } else if refusal is None {
        all_agents_idle && workspaces_idle(parent, workspaces, workspaces.len() as int, now, threshold)
    } else {
        ||| exists|i: int| 0 <= i < agents.len()
            && agent_idle_refusal(parent, #[trigger] agents[i], now, threshold) == refusal
            && agents_idle(parent, agents, i, now, threshold)
        ||| all_agents_idle && exists|i: int| 0 <= i < workspaces.len()
            && workspace_idle_refusal(parent, #[trigger] workspaces[i], now, threshold) == refusal
            && workspaces_idle(parent, workspaces, i, now, threshold)
    }
}

} // verus!
