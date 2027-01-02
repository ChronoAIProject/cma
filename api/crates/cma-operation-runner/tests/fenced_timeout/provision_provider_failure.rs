use cma_operation_runner::fenced_timeout::provision_provider_failure::*;

#[test]
fn create_provider_failure_preserves_startup_ties_and_refusals() {
    use CreateProviderError as Error;
    use CreateProviderFailure as Failure;
    assert_eq!(
        provision_provider_failure(Error::StaleFence, 3),
        Failure::CustodyLost
    );
    assert_eq!(
        provision_provider_failure(Error::RuntimeStartupHold(2), 3),
        Failure::LogRetry
    );
    assert_eq!(
        provision_provider_failure(Error::RuntimeStartupHold(3), 3),
        Failure::Fatal
    );
    assert_eq!(
        provision_provider_failure(Error::RuntimeStartupHold(u32::MAX), 3),
        Failure::Fatal
    );
    for error in [
        Error::Unavailable,
        Error::NativeClaimNotReady,
        Error::NativePoolDefinitionAbsent,
        Error::RuntimeLedgerHold,
        Error::RuntimeCapacity,
        Error::TransactionCleanupCapacityExhausted,
    ] {
        assert_eq!(provision_provider_failure(error, 3), Failure::LogRetry);
    }
    for error in [
        Error::AccessRevoked,
        Error::AtCapacity,
        Error::Rejected,
        Error::DesktopStarting,
        Error::RuntimeContractMismatch,
        Error::RuntimeTargetStartupExited,
    ] {
        assert_eq!(provision_provider_failure(error, 3), Failure::LogFatal);
    }
}
