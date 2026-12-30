use cma_runtime::decisions::Phase;
use cma_runtime::serving_recovery::*;
use vstd::prelude::*;

verus! {

pub fn check_observed_installation_phase(state: ObservedInstallation, ready: Option<bool>) {
    let phase = observed_installation_phase(state, ready);
    assert(phase == Some(Phase::Installed) ==> state is Completed || state is Inherited); // checks observed_installation_phase_rule with serving_recovery_client::check_observed_installation_phase in serving_recovery::installation_phase_preserves_retained_readiness_and_inherited_refusal
    let completed = observed_installation_phase(ObservedInstallation::Completed, None);
    let inherited = observed_installation_phase(ObservedInstallation::Inherited, None);
    let verified = observed_installation_phase(ObservedInstallation::Inherited, Some(true));
    assert(completed == Some(Phase::Installed) && inherited is None && verified == Some(Phase::Installed));
}

pub fn check_shared_read_request(request: FileReadRequest<'_>) {
    let read = shared_read_request(request);
    if let FileReadRequest::Read { bound, path, protected } = request {
        assert(read is Some ==> bound && read->Some_0.path@ == path@); // checks shared_read_request_rule with serving_recovery_client::check_shared_read_request in serving_recovery::shared_read_allows_list_and_only_bound_read
        assert(read is Some ==> read->Some_0.protected@ == protected@);
    }
    let list = shared_read_request(FileReadRequest::List { path: "a", protected: &[] });
    assert(list is Some);
}

pub fn check_shared_file_execution(evidence: HomeReadEvidence) {
    let result = shared_file_execution_step(evidence);
    assert(result is Shared ==> evidence.installation_ready && evidence.journal_absent == Some(true) && evidence.conflicting_bindings == Some(0usize) && evidence.unbound_conflicts == Some(0usize)); // checks shared_file_execution_rule with serving_recovery_client::check_shared_file_execution in serving_recovery::shared_file_execution_requires_all_observations_in_order
    let first = HomeReadEvidence { installation_ready: true, journal_absent: None, conflicting_bindings: None, unbound_conflicts: None };
    let last = HomeReadEvidence { installation_ready: true, journal_absent: Some(true), conflicting_bindings: Some(0), unbound_conflicts: Some(0) };
    let refused = HomeReadEvidence { conflicting_bindings: Some(1), ..last };
    let out_of_order = HomeReadEvidence { journal_absent: None, ..last };
    let step_first = shared_file_execution_step(first);
    let step_last = shared_file_execution_step(last);
    let step_refused = shared_file_execution_step(refused);
    let step_out_of_order = shared_file_execution_step(out_of_order);
    assert(step_first is InspectJournal && step_last is Shared && step_refused is Exclusive && step_out_of_order is InspectJournal);
}

}
