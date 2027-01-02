use cma_core_store::sandbox_storage::retirement_seal_plan::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn check_retirement_deferred_agents() {
        let present = retirement_deferred_agents(Some(37u64));
        assert(present matches RetirementDeferredAgents::Complete(batch) && batch == 37); // checks retirement_deferred_agents_rule as retirement_deferred_agents with retirement_seal_plan_client::check_retirement_deferred_agents in retirement_seal_plan::retirement_seal_preserves_original_event_order_and_write_route
        let absent = retirement_deferred_agents(None::<u64>);
        assert(absent is None);
    }

    pub fn check_retirement_seal_events() {
        let agents = [19u64, 11u64];
        let workspaces = [37u64, 29u64];
        let started = retirement_seal_events(&agents, &workspaces, SandboxStatus::Paused);
        assert(started matches Some(plan) && plan.child_count == 4 && plan.events@.len() == 5 && (plan.events@[4] matches RetirementSealEvent::Started(from) && from is Paused)); // checks retirement_seal_events_rule as retirement_seal_events with retirement_seal_plan_client::check_retirement_seal_events in retirement_seal_plan::retirement_seal_preserves_original_event_order_and_write_route
        let plan = started.unwrap();
        assert(seal_agent_event(plan.events@[0], 19) && seal_agent_event(plan.events@[1], 11));
        assert(seal_workspace_event(plan.events@[agents@.len() as int + 0], workspaces@[0]));
        assert(seal_workspace_event(plan.events@[agents@.len() as int + 1], workspaces@[1]));
        assert(seal_workspace_event(plan.events@[2], 37) && seal_workspace_event(plan.events@[3], 29));
        let replayed = retirement_seal_events(&agents, &workspaces, SandboxStatus::Retiring);
        assert(replayed matches Some(plan) && plan.child_count == 4 && plan.events@.len() == 4);
    }

    pub fn check_retirement_seal_write() {
        let merged = retirement_seal_write(Some(13u64), Some(29u64));
        assert(merged matches RetirementSealWrite::Merged { parent, folded_claim } && parent == 13 && folded_claim == Some(29)); // checks retirement_seal_write_rule as retirement_seal_write with retirement_seal_plan_client::check_retirement_seal_write in retirement_seal_plan::retirement_seal_preserves_original_event_order_and_write_route
        let unmerged = retirement_seal_write(None::<u64>, Some(31u64));
        let without_claim = retirement_seal_write(Some(13u64), None::<u64>);
        assert(unmerged matches RetirementSealWrite::Unmerged { folded_claim } && folded_claim == Some(31));
        assert(without_claim matches RetirementSealWrite::Merged { parent, folded_claim } && parent == 13 && folded_claim is None);
    }
}
