use cma_core_store::workspace_worker_store::scoped_evidence::lease_choice::{
    creation_id, creation_read, creation_result, removal_result, CreationRead,
};
use cma_operation_runner::{claim::Probe, writer::LeasePlan};
use cma_sandbox_domain::lease::ActiveOpLease;
use vstd::prelude::*;

verus! {

pub fn probe_and_actual_presence_choose_the_read() {
    let start = creation_read(Probe::Start, None::<u64>);
    let decode = creation_read(Probe::Decode, Some(7u64));
    let missing = creation_read(Probe::Decode, None::<u64>);
    let retained = creation_read(Probe::Start, Some(7u64));
    let denied = creation_read(Probe::Decline, Some(7u64));
    let ghost exact = start is Start && (decode matches CreationRead::Decode(value) && value == 7)
        && missing is Decline && retained is Decline && denied is Decline;
    assert(exact); // checks workspace_creation_read with workspace_lease_choice_client::probe_and_actual_presence_choose_the_read in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn creation_id_uses_the_exact_workspace(id: &str) {
    let plan = creation_id(id);
    assert(plan.prefix@ == "workspace:"@ && plan.workspace@ == id@ && plan.suffix@ == ":create"@); // checks workspace_creation_id with workspace_lease_choice_client::creation_id_uses_the_exact_workspace in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn creation_resumes_only_the_observed_incumbent(lease: ActiveOpLease) {
    let ghost original = lease;
    let missing = creation_result(LeasePlan::Resume, None);
    let matched = creation_result(LeasePlan::Resume, Some(lease));
    let declined = creation_result(LeasePlan::Decline, None);
    assert(missing == Err(()) && matched == Ok(Some(original)) && declined == Ok(None)); // checks workspace_creation_result with workspace_lease_choice_client::creation_resumes_only_the_observed_incumbent in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

pub fn removal_accepts_the_exact_restart_and_refuses_resume(lease: ActiveOpLease) {
    let ghost original = lease;
    let restart = removal_result(LeasePlan::Restart(lease));
    let resume = removal_result(LeasePlan::Resume);
    let decline = removal_result(LeasePlan::Decline);
    assert(restart == Ok(Some(original)) && resume == Err(()) && decline == Ok(None)); // checks workspace_removal_result with workspace_lease_choice_client::removal_accepts_the_exact_restart_and_refuses_resume in workspace_scoped_evidence::creation_route_refuses_mismatched_observation
}

}
