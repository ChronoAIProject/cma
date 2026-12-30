use cma_core_store::conversation_reopen_fence::rules::{reopen_plan, ReopenPlan};
use vstd::prelude::*;

verus! {
    fn check_reopen(current: bool, restart: Option<u64>) {
        let stale = reopen_plan(false, Some(17u64));
        assert(stale == ReopenPlan::Stale); // checks reopen_write_rule with conversation_reopen_fence_client::check_reopen in conversation_reopen_fence::reopen_fences_agent_before_sandbox_and_stops_on_refusal
        let owned = reopen_plan(true, Some(17u64));
        assert(owned == ReopenPlan::AgentThenSandbox(17u64));
        let ordinary = reopen_plan::<u64>(true, None);
        assert(ordinary == ReopenPlan::Sandbox);
        let plan = reopen_plan(current, restart);
        if let ReopenPlan::AgentThenSandbox(owner) = plan {
            assert(current && restart == Some(owner));
        }
    }
}
