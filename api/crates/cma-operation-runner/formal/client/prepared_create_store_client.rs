use cma_operation_runner::fenced_timeout::prepared_create_store_rules::{
    prepared_publication_receipt_matches, prepared_rollback_read_allowed,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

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
