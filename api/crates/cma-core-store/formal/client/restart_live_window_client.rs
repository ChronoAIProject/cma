use cma_core_store::agent_restart_dispatch::live_window::restart_live_window;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
fn both_numbered_ends_constrain_a_restart() {
    let plan = restart_live_window();
    assert(plan.conjunction@ == "$and"@ && plan.comparison@ == "$gt"@);
    assert(plan.fields@[0]@ == "$op_lease.lease_until_ms"@ && plan.fields@[1]@ == "$op_lease.deadline_at_ms"@); // checks restart_live_window_rule with restart_live_window_client::both_numbered_ends_constrain_a_restart in restart_dispatch_record::a_recorded_open_is_used_again_without_a_write
}
}
