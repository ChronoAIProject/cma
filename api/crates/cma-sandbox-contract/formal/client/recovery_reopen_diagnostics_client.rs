use cma_sandbox_contract::{
    error::AdapterError,
    recovery_diagnostics::{recovery_admitted, recovery_proof_correlation, recovery_refusal_category, recovery_result_reason, Reason, Stage},
    reopen_diagnostics::{error_kind, outcome, reopen_failure},
};
use vstd::prelude::*;

verus! {

pub fn check_recovery_categories(error: &AdapterError, refusal: Reason) {
    let reported = recovery_refusal_category(error, refusal);
    let ghost unavailable = error is Unavailable || error is RuntimeStartupHold || error is RuntimeCapacity
        || error is TransactionCleanupCapacityExhausted || error is AtCapacity;
    assert(unavailable ==> reported == Reason::Unavailable); // checks recovery_refusal_category_rule with recovery_reopen_diagnostics_client::check_recovery_categories in recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    assert(!unavailable ==> reported == refusal);
    let rejected = AdapterError::AccessRevoked;
    let preserved = recovery_refusal_category(&rejected, Reason::HomeChanged);
    assert(preserved == Reason::HomeChanged);
}

pub fn check_recovery_result(error: AdapterError) {
    let applied: Result<u8, AdapterError> = Ok(42);
    let success = recovery_result_reason(&applied, Reason::Cancelled);
    assert(success == Reason::Success); // checks recovery_result_reason_rule with recovery_reopen_diagnostics_client::check_recovery_result in recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    let refused: Result<u8, AdapterError> = Err(error);
    if let Err(failure) = &refused {
        let result_reason = recovery_result_reason(&refused, Reason::HomeChanged);
        let category = recovery_refusal_category(failure, Reason::HomeChanged);
        assert(result_reason == category);
    }
}

pub fn check_recovery_projection(stage: Stage) {
    let proof = recovery_proof_correlation(Stage::Proof);
    assert(proof);
    let admission = recovery_proof_correlation(Stage::Admission);
    assert(!admission); // checks recovery_proof_correlation_rule with recovery_reopen_diagnostics_client::check_recovery_projection in recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    let present = recovery_proof_correlation(stage);
    assert(present == (stage is Proof));
}

pub fn check_recovery_admission(stage: Stage, reason: Reason) {
    let accepted = recovery_admitted(Stage::Admission, Reason::Success);
    assert(accepted);
    let wrong_stage = recovery_admitted(Stage::Proof, Reason::Success);
    let wrong_reason = recovery_admitted(Stage::Admission, Reason::Cancelled);
    assert(!wrong_stage && !wrong_reason); // checks recovery_admitted_rule with recovery_reopen_diagnostics_client::check_recovery_admission in recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    let admitted = recovery_admitted(stage, reason);
    assert(admitted == (stage is Admission && reason is Success));
}

pub fn check_reopen_error(error: &AdapterError) {
    let label = error_kind(error);
    assert((error is AccessRevoked) ==> label@ == "access_revoked"@); // checks reopen_error_label_rule with recovery_reopen_diagnostics_client::check_reopen_error in reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    assert((label@ == "unavailable"@) == (error is Unavailable));
    assert((label@ == "runtime_startup_hold"@) == (error is RuntimeStartupHold));
    let desktop = error_kind(&AdapterError::DesktopFailed);
    assert(desktop@ == "desktop_failed"@);
}

pub fn check_reopen_result(error: AdapterError) {
    let applied: Result<u8, AdapterError> = Ok(42);
    let success = outcome(&applied);
    assert(success@ == "ok"@); // checks reopen_result_label_rule with recovery_reopen_diagnostics_client::check_reopen_result in reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    let refused: Result<u8, AdapterError> = Err(error);
    if let Err(failure) = &refused {
        let result_label = outcome(&refused);
        let error_label = error_kind(failure);
        assert(result_label@ == error_label@);
    }
}

pub fn check_reopen_failure(label: &str) {
    let failure = reopen_failure("access_revoked");
    assert(failure); // checks reopen_failure_rule with recovery_reopen_diagnostics_client::check_reopen_failure in reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    let success = reopen_failure("ok");
    let cancelled = reopen_failure("cancelled");
    assert(!success && !cancelled);
    let failed = reopen_failure(label);
    assert(failed == (label@ != "ok"@ && label@ != "cancelled"@));
}

}
