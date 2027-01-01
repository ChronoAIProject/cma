//! Complete persisted child evidence for inactivity without a live Agent.
pub mod children;

use crate::agent::Agent;
use crate::agent_work::AgentWorkLease;
use crate::inactivity::InactivityPauseRefusal as Refusal;
use crate::pause::unrefused_pause;
use crate::sandbox::Sandbox;
use crate::workspace::Workspace;
use children::{first_idle_refusal, IdleAgent, IdleParent, IdleWorkspace};

// formal: core — Pass the refusal of the check. | pause::unrefused_pause
pub fn agentless_idle_with_children<Request>(
    sandbox: &Sandbox<Request>,
    agents: &[Agent],
    workspaces: &[Workspace],
    observed_at: &str,
    threshold: u64,
) -> bool {
    unrefused_pause(Some(agentless_idle_refusal(
        sandbox,
        agents,
        workspaces,
        observed_at,
        threshold,
    )))
}

// formal: core — Pass the stored parts of the Sandbox and of every child in their order. | idle_evidence::children::first_idle_refusal
pub fn agentless_idle_refusal<Request>(
    sandbox: &Sandbox<Request>,
    agents: &[Agent],
    workspaces: &[Workspace],
    observed_at: &str,
    threshold: u64,
) -> Option<Refusal> {
    let agents: Vec<_> = agents.iter().map(retained_agent).collect();
    let workspaces: Vec<_> = workspaces.iter().map(retained_workspace).collect();
    first_idle_refusal(
        IdleParent {
            sandbox: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            created_at: &sandbox.created_at,
            last_activity_at: &sandbox.last_activity_at,
            runtime: sandbox.runtime.as_ref(),
        },
        &agents,
        &workspaces,
        observed_at,
        threshold,
    )
}

// formal: no decision — Borrow the stored parts of one Agent and ask its work state whether it is settled.
fn retained_agent(agent: &Agent) -> IdleAgent<'_, AgentWorkLease> {
    IdleAgent {
        sandbox: agent.sandbox_id.as_str(),
        owner: agent.owner.as_str(),
        status: agent.status,
        settled: agent.work.is_settled(),
        lease: agent.work.lease.as_ref(),
        active_turn: agent.conversation.active_turn,
        queued: agent.conversation.queued_messages.len(),
        updated_at: &agent.updated_at,
    }
}

// formal: no decision — Borrow the stored parts of one Workspace and ask it whether its work is settled.
fn retained_workspace(workspace: &Workspace) -> IdleWorkspace<'_> {
    IdleWorkspace {
        sandbox: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
        status: workspace.status,
        settled: workspace.work_is_settled(),
        created_at: &workspace.created_at,
        ready_at: workspace.ready_at.as_deref(),
        removed_at: workspace.removed_at.as_deref(),
    }
}
