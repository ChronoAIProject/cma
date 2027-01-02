use cma_sandbox_ops::retained_recovery_error::{
    adapter_recovery_failure, suspended_recovery_store_error, SuspendedRecoveryError,
};
use cma_sandbox_ops::review_rules::RecoveryFailure;
use vstd::prelude::*;

verus! {

pub fn check_adapter_recovery_failure() {
    let startup = adapter_recovery_failure("RuntimeStartupHold", true);
    let unavailable = adapter_recovery_failure("Unavailable", false);
    let runtime = adapter_recovery_failure("RuntimeCapacity", true);
    let cleanup = adapter_recovery_failure("TransactionCleanupCapacityExhausted", false);
    let capacity = adapter_recovery_failure("AtCapacity", false);
    let nearby = adapter_recovery_failure("InputAuthorityUnavailable", false);
    let history = adapter_recovery_failure("InputAuthorityUnavailable", true);
    assert(startup is EvidenceUnavailable && unavailable is EvidenceUnavailable && runtime is EvidenceUnavailable && cleanup is EvidenceUnavailable && capacity is EvidenceUnavailable && nearby is AuthorityChanged && history is ProviderEvidenceRefused); // checks adapter_recovery_failure_result with retained_recovery_error_client::check_adapter_recovery_failure in retained_recovery_error_cases::five_adapter_errors_are_temporary_on_both_reads
}

pub fn check_suspended_recovery_store_error() {
    let temporary = suspended_recovery_store_error(RecoveryFailure::EvidenceUnavailable);
    let authority = suspended_recovery_store_error(RecoveryFailure::AuthorityChanged);
    let provider = suspended_recovery_store_error(RecoveryFailure::ProviderEvidenceRefused);
    assert((temporary matches SuspendedRecoveryError::Unavailable(detail) && detail@ == "suspended native recovery evidence is unavailable"@) && (authority matches SuspendedRecoveryError::InvalidTransaction(detail) && detail@ == "suspended native recovery evidence was refused"@) && (provider matches SuspendedRecoveryError::InvalidTransaction(detail) && detail@ == "suspended native recovery evidence was refused"@)); // checks suspended_recovery_store_error_result with retained_recovery_error_client::check_suspended_recovery_store_error in retained_recovery_error_cases::suspended_recovery_preserves_both_store_diagnostics
}

}
