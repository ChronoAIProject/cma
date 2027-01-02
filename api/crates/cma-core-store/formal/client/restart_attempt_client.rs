use cma_core_store::agent_control_transaction::restart_admission::attempt::rules::*;
use vstd::prelude::*;

verus! {

fn only_a_request_without_an_acceptance_is_admitted() {
    let stored = requested(Some(7u64));
    let new = requested::<u64>(None);
    assert(stored == Requested::Repeated(7u64) && new is New); // checks restart_request_rule with restart_attempt_client::only_a_request_without_an_acceptance_is_admitted in restart_attempt::a_stored_acceptance_is_answered_without_a_write
}

fn only_a_transient_error_and_a_taken_key_run_again() {
    let refused = refused_step::<u64, u64>(Refused::Domain(7u64));
    let failed = refused_step::<u64, u64>(Refused::Driver { error: 8u64, transient: false, taken: false });
    let passing = refused_step::<u64, u64>(Refused::Driver { error: 8u64, transient: true, taken: false });
    let lost = refused_step::<u64, u64>(Refused::Driver { error: 8u64, transient: false, taken: true });
    assert(refused == RefusedStep::<u64, u64>::Refuse(7u64) && failed == RefusedStep::<u64, u64>::Fail(8u64) && passing is Again && lost is Again); // checks restart_refusal_rule with restart_attempt_client::only_a_transient_error_and_a_taken_key_run_again in restart_attempt::every_refusal_has_its_step
}

} // verus!
