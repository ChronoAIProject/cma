use cma_sandbox_ops::agent_worker::connection_demand_rules::connection_demand;
use vstd::prelude::*;

verus! {

pub fn check_connection_demand_rule() {
    let maintenance = connection_demand(true, true, false, false, Some(None));
    let refused = connection_demand(false, true, false, false, Some(None));
    let unchecked = connection_demand(false, false, false, false, Some(None));
    let idle = connection_demand(false, true, true, false, Some(None));
    let busy = connection_demand(false, true, true, true, Some(None));
    let unconfigured = connection_demand(false, true, true, false, None);
    let requested = connection_demand(false, true, true, false, Some(Some(true)));
    let unrequested = connection_demand(false, true, true, false, Some(Some(false)));
    let ghost exact = maintenance is Retain && refused is Skip && unchecked is ReadDemand
        && idle is ReadDemand && busy is Retain && unconfigured is Retain
        && requested is Retain && unrequested is Skip;
    assert(exact); // checks connection_demand_rule with check_connection_demand_rule in retained_connection::connection_demand_reads_only_an_admitted_idle_agent
}

}
