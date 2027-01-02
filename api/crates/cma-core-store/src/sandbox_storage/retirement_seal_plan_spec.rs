verus! {
    pub open spec fn retirement_deferred_agents_rule<A>(captured: Option<A>, plan: RetirementDeferredAgents<A>) -> bool {
        match plan {
            RetirementDeferredAgents::None => captured is None,
            RetirementDeferredAgents::Complete(batch) => captured == Some(batch),
        }
    }

    pub open spec fn seal_agent_event<A, W>(event: RetirementSealEvent<'_, A, W>, agent: A) -> bool {
        event matches RetirementSealEvent::AgentDeleted(actual) && *actual == agent
    }

    pub open spec fn seal_workspace_event<A, W>(event: RetirementSealEvent<'_, A, W>, workspace: W) -> bool {
        event matches RetirementSealEvent::WorkspaceRemoved(actual) && *actual == workspace
    }

    pub open spec fn retirement_seal_events_rule<A, W>(
        agents: &[A], workspaces: &[W], previous: SandboxStatus, plan: Option<RetirementSealEvents<'_, A, W>>,
    ) -> bool {
        let children = (agents@.len() + workspaces@.len()) as int;
        match plan {
            None => children > usize::MAX as int,
            Some(plan) => {
                let events = plan.events@;
                &&& plan.child_count as int == children
                &&& events.len() == children + (if previous is Retiring { 0int } else { 1int })
                &&& forall|i: int| 0 <= i < agents@.len() ==>
                    #[trigger] seal_agent_event(events[i], agents@[i])
                &&& forall|i: int| 0 <= i < workspaces@.len() ==>
                    #[trigger] seal_workspace_event(events[agents@.len() + i], workspaces@[i])
                &&& (!(previous is Retiring) ==> (events[children] matches RetirementSealEvent::Started(from)
                    && from == previous))
            },
        }
    }

    pub open spec fn retirement_seal_write_rule<D, C>(
        deferred: Option<D>, folded_claim: Option<C>, plan: RetirementSealWrite<D, C>,
    ) -> bool {
        match plan {
            RetirementSealWrite::Merged { parent, folded_claim: claim } =>
                deferred == Some(parent) && claim == folded_claim,
            RetirementSealWrite::Unmerged { folded_claim: claim } =>
                deferred is None && claim == folded_claim,
        }
    }
}
