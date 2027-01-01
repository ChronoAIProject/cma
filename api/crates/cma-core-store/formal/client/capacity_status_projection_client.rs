use cma_core_store::agent_capacity_recovery::{
    result_rules::ResultPhase,
    status_projection::{recovery_status_observe, recovery_status_retry_at},
};
use vstd::prelude::*;

verus! {

fn admitted_preserves_the_original_time() {
    let admitted = recovery_status_retry_at(ResultPhase::Admitted, 73u64);
    let attaching = recovery_status_retry_at(ResultPhase::Attaching, 73u64);
    let completed = recovery_status_retry_at(ResultPhase::Completed, 73u64);
    let superseded = recovery_status_retry_at(ResultPhase::Superseded, 73u64);
    let ghost expected = admitted == Some(73u64) && attaching is None && completed is None && superseded is None;
    assert(expected); // checks recovery_status_retry_rule with capacity_status_projection_client::admitted_preserves_the_original_time in recovery_status_projection::only_admitted_work_exposes_its_original_ready_time
}

fn only_enabled_unkeyed_status_observes() {
    let request = 7u64;
    let allowed = recovery_status_observe::<u64>(true, None);
    let keyed = recovery_status_observe(true, Some(&request));
    let disabled = recovery_status_observe::<u64>(false, None);
    assert(allowed && !keyed && !disabled); // checks recovery_status_observe_rule with capacity_status_projection_client::only_enabled_unkeyed_status_observes in recovery_status_projection::observation_requires_flag_and_no_request
}

}
