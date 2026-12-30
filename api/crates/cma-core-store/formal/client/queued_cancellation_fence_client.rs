use cma_core_store::queued_cancellation_fence::rules::{agent_update_plan, AgentUpdate};
use vstd::prelude::*;

verus! {
    fn check_prepared(update: Option<u64>) {
        let prepared = agent_update_plan(Some(17u64));
        assert(prepared == AgentUpdate::Prepared(17u64)); // checks queued_agent_update_rule with queued_cancellation_fence_client::check_prepared in queued_cancellation_fence::prepared_agent_update_is_applied_before_sandbox_fence
        let absent = agent_update_plan::<u64>(None);
        assert(absent == AgentUpdate::AddFence);
        match agent_update_plan(update) {
            AgentUpdate::Prepared(exact) => assert(update == Some(exact)),
            AgentUpdate::AddFence => assert(update.is_none()),
        }
    }
}
