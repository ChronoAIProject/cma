use cma_core_store::agent_capacity_recovery::restart_route::{recovery_restart_route, RestartRoute};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn recovery_evidence_precedes_ordinary_restart() {
    let legacy = recovery_restart_route(false, false, false, AgentStatus::Failed, true, 17);
    let ordinary = recovery_restart_route(true, false, false, AgentStatus::Ready, false, 19);
    let failed = recovery_restart_route(true, false, false, AgentStatus::Ready, true, 19);
    let unready = recovery_restart_route(true, false, false, AgentStatus::Failed, false, 19);
    let publication = recovery_restart_route(true, false, true, AgentStatus::Working, false, 20);
    let legacy_with_evidence = recovery_restart_route(false, true, false, AgentStatus::Ready, false, 21);
    let retained = recovery_restart_route(true, true, false, AgentStatus::Failed, true, 22);
    let ghost expected = legacy == RestartRoute::Ordinary(17)
        && ordinary == RestartRoute::Ordinary(19) && failed is Deferred && unready is Deferred
        && publication is Deferred && legacy_with_evidence is InvalidEvidence && retained is ReadRetained;
    assert(expected); // checks recovery_restart_route_rule with capacity_restart_route_client::recovery_evidence_precedes_ordinary_restart in recovery_restart_route::restart_route_retains_evidence_precedence_and_revision
}

}
