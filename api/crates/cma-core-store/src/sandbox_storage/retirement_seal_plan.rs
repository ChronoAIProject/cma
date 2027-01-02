//! Ordered events and original write routes for a retained retirement seal.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_seal_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementDeferredAgents<A> {
    None,
    Complete(A),
}

/// Rule — Complete only the deferred Agent batch supplied by inventory capture.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_deferred_agents_rule(captured, plan)))]
pub fn retirement_deferred_agents<A>(captured: Option<A>) -> RetirementDeferredAgents<A> {
    match captured {
        None => RetirementDeferredAgents::None,
        Some(batch) => RetirementDeferredAgents::Complete(batch),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementSealEvent<'a, A, W> {
    AgentDeleted(&'a A),
    WorkspaceRemoved(&'a W),
    Started(SandboxStatus),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementSealEvents<'a, A, W> {
    pub child_count: usize,
    pub events: Vec<RetirementSealEvent<'a, A, W>>,
}

/// Rule — Record ordered Agent and Workspace events before a newly admitted retirement event.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_seal_events_rule(agents, workspaces, previous, plan)))]
pub fn retirement_seal_events<'a, A, W>(
    agents: &'a [A],
    workspaces: &'a [W],
    previous: SandboxStatus,
) -> Option<RetirementSealEvents<'a, A, W>> {
    let Some(child_count) = agents.len().checked_add(workspaces.len()) else {
        return None;
    };
    let mut events = Vec::new();
    let mut agent_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            agent_index <= agents@.len(), events@.len() == agent_index,
            forall|i: int| 0 <= i < agent_index ==>
                #[trigger] seal_agent_event(events@[i], agents@[i]),
        decreases agents@.len() - agent_index,
    ))]
    while agent_index < agents.len() {
        events.push(RetirementSealEvent::AgentDeleted(&agents[agent_index]));
        agent_index += 1;
    }
    let mut workspace_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            workspace_index <= workspaces@.len(), events@.len() == agents@.len() + workspace_index,
            forall|i: int| 0 <= i < agents@.len() ==>
                #[trigger] seal_agent_event(events@[i], agents@[i]),
            forall|i: int| 0 <= i < workspace_index ==>
                #[trigger] seal_workspace_event(events@[agents@.len() + i], workspaces@[i]),
        decreases workspaces@.len() - workspace_index,
    ))]
    while workspace_index < workspaces.len() {
        events.push(RetirementSealEvent::WorkspaceRemoved(
            &workspaces[workspace_index],
        ));
        workspace_index += 1;
    }
    if !matches!(previous, SandboxStatus::Retiring) {
        events.push(RetirementSealEvent::Started(previous));
    }
    Some(RetirementSealEvents {
        child_count,
        events,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementSealWrite<D, C> {
    Merged { parent: D, folded_claim: Option<C> },
    Unmerged { folded_claim: Option<C> },
}

/// Rule — Carry the same claim into the selected existing parent-write path.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_seal_write_rule(deferred, folded_claim, plan)))]
pub fn retirement_seal_write<D, C>(
    deferred: Option<D>,
    folded_claim: Option<C>,
) -> RetirementSealWrite<D, C> {
    match deferred {
        Some(parent) => RetirementSealWrite::Merged {
            parent,
            folded_claim,
        },
        None => RetirementSealWrite::Unmerged { folded_claim },
    }
}
