use cma_operation_runner::fenced_timeout::prepared_create_store_rules::{
    prepared_checkpoint_cas, prepared_owned_runtime_matches, prepared_publication_receipt_matches,
    prepared_rollback_read_allowed, PreparedCheckpointObservation, PreparedCheckpointStep,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::{exact_runtime_binding_fields, RuntimeBinding};
use vstd::prelude::*;

verus! {

pub fn check_prepared_checkpoint_cas(matched: u64, prior: Option<u64>) {
    let previous = prepared_checkpoint_cas(PreparedCheckpointObservation::Prior(prior));
    let present = prepared_checkpoint_cas(PreparedCheckpointObservation::Prior(Some(71u64)));
    let absent = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::Prior(None));
    let written = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::WriteMatched(matched));
    let one = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::WriteMatched(1));
    let zero = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::WriteMatched(0));
    let detached = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::Kind(MajorOpKind::ProvisionSandbox));
    let prepared = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::Kind(MajorOpKind::ClaimPreparedSandbox));
    let foreign = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::Kind(MajorOpKind::CreateWorkspace));
    let executing = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::Phase(OpExecPhase::Executing));
    let rollback = prepared_checkpoint_cas::<u64>(PreparedCheckpointObservation::Phase(OpExecPhase::FencingRollback));
    assert((written is Applied <==> matched == 1) && (written is Superseded <==> matched != 1) && (previous is RequireAbsent <==> prior is None) && (prior matches Some(original) ==> previous == PreparedCheckpointStep::RequireOriginal(original)) && (present matches PreparedCheckpointStep::RequireOriginal(original) && original == 71) && absent is RequireAbsent && one is Applied && zero is Superseded && detached is DetachedOnly && prepared is Prepared && foreign is Conflict && executing is Conflict && rollback is BuildPhaseSelector); // checks prepared_checkpoint_cas_result with prepared_create_store_client::check_prepared_checkpoint_cas in fenced_timeout::prepared_create_store::rollback_checkpoint_requires_the_original_prior_evidence
}

pub fn check_prepared_owned_runtime(reserved: &RuntimeBinding, sandbox: &RuntimeBinding) {
    let result = prepared_owned_runtime_matches(Some(reserved), Some(sandbox));
    let missing = prepared_owned_runtime_matches(Some(reserved), None);
    let identical = prepared_owned_runtime_matches(Some(reserved), Some(reserved));
    let ghost left = exact_runtime_binding_fields(reserved);
    let ghost right = exact_runtime_binding_fields(sandbox);
    assert((result <==> (left.0, left.1, left.2, left.3) == (right.0, right.1, right.2, right.3)) && !missing && identical); // checks prepared_owned_runtime_result with prepared_create_store_client::check_prepared_owned_runtime in fenced_timeout::prepared_create_store::claimed_preparation_keeps_its_exact_runtime_process
}

pub fn check_prepared_publication_receipt(
    kind: MajorOpKind, current: u64, original: &str, returned: u64, reply: &str,
) {
    let result = prepared_publication_receipt_matches(kind, current, original, returned, reply);
    let accepted = prepared_publication_receipt_matches(
        MajorOpKind::ClaimPreparedSandbox, 18, "admitted-key", 18, "admitted-key",
    );
    let old_fence = prepared_publication_receipt_matches(
        MajorOpKind::ClaimPreparedSandbox, 18, "admitted-key", 17, "admitted-key",
    );
    let wrong_key = prepared_publication_receipt_matches(
        MajorOpKind::ClaimPreparedSandbox, 18, "admitted-key", 18, "replacement-key",
    );
    let wrong_kind = prepared_publication_receipt_matches(
        MajorOpKind::ProvisionSandbox, 18, "admitted-key", 18, "admitted-key",
    );
    let ghost expected = kind is ClaimPreparedSandbox && returned == current && reply@ == original@;
    assert((result <==> expected) && accepted && !old_fence && !wrong_key && !wrong_kind); // checks prepared_publication_receipt_result with prepared_create_store_client::check_prepared_publication_receipt in fenced_timeout::prepared_create_store::publication_keeps_the_original_key_under_current_custody
}

pub fn check_prepared_rollback_read(kind: MajorOpKind, phase: OpExecPhase) {
    let result = prepared_rollback_read_allowed(kind, phase);
    let prepared = prepared_rollback_read_allowed(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback);
    let executing = prepared_rollback_read_allowed(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    let cold = prepared_rollback_read_allowed(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback);
    assert((result <==> (kind is ClaimPreparedSandbox && phase is FencingRollback)) && prepared && !executing && !cold); // checks prepared_rollback_read_result with prepared_create_store_client::check_prepared_rollback_read in fenced_timeout::prepared_create_store::rollback_read_requires_the_prepared_rollback_phase
}

}
