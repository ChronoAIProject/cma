use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_ops::lifecycle_callback_rules::{lifecycle_callback, LifecycleCallback, LifecycleCallbackRead};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_callback_rule() {
    let unknown = lifecycle_callback(LifecycleCallbackRead::Unknown);
    let missing = lifecycle_callback(LifecycleCallbackRead::Missing);
    let deleted = lifecycle_callback(LifecycleCallbackRead::Observed {
        status: AgentStatus::Deleted, agent_id: "gone",
    });
    let ready = lifecycle_callback(LifecycleCallbackRead::Observed {
        status: AgentStatus::Ready, agent_id: "ready",
    });
    let failed = lifecycle_callback(LifecycleCallbackRead::Observed {
        status: AgentStatus::Failed, agent_id: "observed",
    });
    let ghost exact = unknown is Unknown && missing is Clear && deleted is Clear
        && match ready { LifecycleCallback::Format(id) => id@ == "ready"@, _ => false }
        && match failed { LifecycleCallback::Format(id) => id@ == "observed"@, _ => false };
    assert(exact); // checks lifecycle_callback_rule with check_lifecycle_callback_rule in lifecycle_readiness::lifecycle_callback_distinguishes_unknown_cleared_and_observed
}

}
