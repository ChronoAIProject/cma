use cma_operation_runner::fenced_timeout::{image_recovery::ImageRecoveryFailure, Confirmed, PhaseBError};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::worker::receiver_acquisition_rules::{
    bound_receiver_witness, receiver_candidate_parent, receiver_operation_admitted,
    reclaimed_receiver, stopped_provider_observation, undispatched_create_witness,
};
use vstd::prelude::*;

verus! {
pub fn check_receiver_candidate_parent_rule(candidate: &str, parent: &str) {
    let actual = receiver_candidate_parent(candidate, parent);
    let exact = receiver_candidate_parent("a", "a");
    let foreign = receiver_candidate_parent("a", "b");
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign); // checks receiver_candidate_parent_rule with receiver_acquisition::check_receiver_candidate_parent_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual == (candidate@ == parent@));
}

pub fn check_receiver_operation_admitted_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind) {
    let actual = receiver_operation_admitted(expected, durable, kind);
    let exact = receiver_operation_admitted(Some("a"), "a", MajorOpKind::ReviveSandbox);
    let foreign = receiver_operation_admitted(Some("b"), "a", MajorOpKind::ReviveSandbox);
    let discovered = receiver_operation_admitted(None, "a", MajorOpKind::PauseSandbox);
    let retirement = receiver_operation_admitted(None, "a", MajorOpKind::RetireSandbox);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign && discovered && !retirement); // checks receiver_operation_admitted_rule with receiver_acquisition::check_receiver_operation_admitted_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual == (match expected { Some(pinned) => pinned@ == durable@, None => true }
        && !(kind is RetireSandbox)));
}

pub fn check_reclaimed_receiver_rule(confirmation: Confirmed<u64>) {
    let actual = reclaimed_receiver(confirmation);
    let applied = reclaimed_receiver(Confirmed::Applied(17u64));
    let replayed = reclaimed_receiver(Confirmed::Replayed(23u64));
    let stale = reclaimed_receiver::<u64>(Confirmed::StaleFence);
    let superseded = reclaimed_receiver::<u64>(Confirmed::Superseded);
    assert(applied == Some(17u64) && replayed == Some(23u64) && stale is None && superseded is None); // checks reclaimed_receiver_rule with receiver_acquisition::check_reclaimed_receiver_rule in receiver_placement::receiver_reclaim_reads_and_writes_only_the_selected_route
    assert(match confirmation {
        Confirmed::Applied(written) | Confirmed::Replayed(written) => actual == Some(written),
        Confirmed::StaleFence | Confirmed::Superseded => actual is None,
    });
}

pub fn check_stopped_provider_observation_rule(observed: Result<Option<u64>, PhaseBError<u64, u64>>) {
    let absent = stopped_provider_observation::<u64, u64, u64>(Ok(None));
    let present = stopped_provider_observation::<u64, u64, u64>(Ok(Some(37u64)));
    let lost = stopped_provider_observation::<u64, u64, u64>(Err(PhaseBError::CustodyLost));
    assert(absent == Ok(Some(None)) && present == Ok(Some(Some(37u64))) && lost == Ok(None)); // checks stopped_provider_observation_rule with receiver_acquisition::check_stopped_provider_observation_rule in receiver_placement::receiver_provider_qualification_keeps_raw_results_and_witnesses
    let ghost original = observed;
    let result = stopped_provider_observation(observed);
    assert(result == match original {
        Ok(proof) => Ok(Some(proof)),
        Err(PhaseBError::RetainedRuntimeUnverified) => Err(ImageRecoveryFailure::RetainedRuntimeUnverified),
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => Err(ImageRecoveryFailure::ProviderFinalityMissing),
        Err(PhaseBError::CustodyLost | PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. }) => Ok(None),
    });
}

pub fn check_bound_receiver_witness_rule(kind: MajorOpKind, phase: OpExecPhase) {
    let actual = bound_receiver_witness(kind, phase);
    let pause = bound_receiver_witness(MajorOpKind::PauseSandbox, OpExecPhase::Executing);
    let rollback = bound_receiver_witness(MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback);
    let revive = bound_receiver_witness(MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
    assert(pause is Some && pause.unwrap()@ == "custody_confirmed"@ && rollback is None && revive is None); // checks bound_receiver_witness_rule with receiver_acquisition::check_bound_receiver_witness_rule in receiver_placement::receiver_provider_qualification_keeps_raw_results_and_witnesses
    assert((actual is Some) == (kind is PauseSandbox && phase is Executing));
    assert(actual is Some ==> actual.unwrap()@ == "custody_confirmed"@);
}

pub fn check_undispatched_create_witness_rule(phase: OpExecPhase) {
    let actual = undispatched_create_witness(phase);
    let executing = undispatched_create_witness(OpExecPhase::Executing);
    let rollback = undispatched_create_witness(OpExecPhase::FencingRollback);
    assert(executing is Some && executing.unwrap()@ == "undispatched_create_confirmed"@ && rollback is None); // checks undispatched_create_witness_rule with receiver_acquisition::check_undispatched_create_witness_rule in receiver_placement::receiver_provider_qualification_keeps_raw_results_and_witnesses
    assert((actual is Some) == (phase is Executing));
    assert(actual is Some ==> actual.unwrap()@ == "undispatched_create_confirmed"@);
}
}
