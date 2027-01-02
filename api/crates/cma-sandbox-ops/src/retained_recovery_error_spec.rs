verus! {

pub open spec fn adapter_recovery_failure_result(
    kind: &str, history: bool, result: RecoveryFailure,
) -> bool {
    crate::review_rules::recovery_failure_rule(
        kind@ == "RuntimeStartupHold"@
            || kind@ == "Unavailable"@
            || kind@ == "RuntimeCapacity"@
            || kind@ == "TransactionCleanupCapacityExhausted"@
            || kind@ == "AtCapacity"@,
        history,
        result,
    )
}

pub open spec fn suspended_recovery_store_error_result(
    failure: RecoveryFailure, result: SuspendedRecoveryError,
) -> bool {
    if failure is EvidenceUnavailable {
        result matches SuspendedRecoveryError::Unavailable(detail)
            && detail@ == "suspended native recovery evidence is unavailable"@
    } else {
        result matches SuspendedRecoveryError::InvalidTransaction(detail)
            && detail@ == "suspended native recovery evidence was refused"@
    }
}

}
