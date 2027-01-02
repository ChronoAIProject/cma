use cma_sandbox_ops::retained_recovery_error::{
    SuspendedRecoveryError, adapter_recovery_failure, suspended_recovery_store_error,
};
use cma_sandbox_ops::review_rules::RecoveryFailure;

#[test]
fn five_adapter_errors_are_temporary_on_both_reads() {
    for kind in [
        "RuntimeStartupHold",
        "Unavailable",
        "RuntimeCapacity",
        "TransactionCleanupCapacityExhausted",
        "AtCapacity",
    ] {
        assert_eq!(
            adapter_recovery_failure(kind, false),
            RecoveryFailure::EvidenceUnavailable
        );
        assert_eq!(
            adapter_recovery_failure(kind, true),
            RecoveryFailure::EvidenceUnavailable
        );
    }
    for kind in [
        "InputAuthorityUnavailable",
        "RuntimeLedgerHold",
        "Rejected",
        "",
    ] {
        assert_eq!(
            adapter_recovery_failure(kind, false),
            RecoveryFailure::AuthorityChanged
        );
        assert_eq!(
            adapter_recovery_failure(kind, true),
            RecoveryFailure::ProviderEvidenceRefused
        );
    }
}

#[test]
fn suspended_recovery_preserves_both_store_diagnostics() {
    assert_eq!(
        suspended_recovery_store_error(RecoveryFailure::EvidenceUnavailable),
        SuspendedRecoveryError::Unavailable("suspended native recovery evidence is unavailable"),
    );
    for failure in [
        RecoveryFailure::AuthorityChanged,
        RecoveryFailure::ProviderEvidenceRefused,
    ] {
        assert_eq!(
            suspended_recovery_store_error(failure),
            SuspendedRecoveryError::InvalidTransaction(
                "suspended native recovery evidence was refused"
            ),
        );
    }
}
