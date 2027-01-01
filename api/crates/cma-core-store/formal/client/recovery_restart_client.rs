use cma_core_store::agent_capacity_recovery::restart::rules::*;
use cma_core_store::agent_capacity_recovery::result_rules::ResultPhase;
use vstd::prelude::*;

verus! {

fn only_completed_work_goes_to_the_last_proof() {
    let completed = retained_step(Some(7u64), Some(ResultPhase::Completed));
    let attaching = retained_step(Some(7u64), Some(ResultPhase::Attaching));
    let absent = retained_step(None::<u64>, None);
    assert(completed == RetainedStep::Prove(7u64) && attaching is Next && absent is Wait); // checks recovery_retained_step_rule with recovery_restart_client::only_completed_work_goes_to_the_last_proof in recovery_restart::only_completed_work_goes_to_the_last_proof
}

} // verus!
