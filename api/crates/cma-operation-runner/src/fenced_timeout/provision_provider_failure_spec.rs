verus! {

pub open spec fn provision_provider_failure_result(
    error: CreateProviderError, start_limit: u32, result: CreateProviderFailure,
) -> bool {
    match error {
        CreateProviderError::StaleFence => result is CustodyLost,
        CreateProviderError::RuntimeStartupHold(count) =>
            (result is Fatal <==> count >= start_limit) && (result is LogRetry <==> count < start_limit),
        CreateProviderError::PromptNotWritten
        | CreateProviderError::InputAuthorityUnavailable
        | CreateProviderError::Unavailable
        | CreateProviderError::NativeClaimNotReady
        | CreateProviderError::NativePoolDefinitionAbsent
        | CreateProviderError::RuntimeLedgerHold
        | CreateProviderError::TransactionCleanupCapacityExhausted
        | CreateProviderError::RuntimeCapacity => result is LogRetry,
        CreateProviderError::DesktopStarting
        | CreateProviderError::DesktopFailed
        | CreateProviderError::Rejected
        | CreateProviderError::InitializeWorkspaceDiscarded
        | CreateProviderError::AdmittedSandboxSpecDrift
        | CreateProviderError::NativePoolConfigurationDrift
        | CreateProviderError::NativePoolBindingUidMismatch
        | CreateProviderError::NativePoolTargetWatermarkDrift
        | CreateProviderError::NativePoolTargetSuperseded
        | CreateProviderError::NativePoolDrainUnrecordedClaim
        | CreateProviderError::NativePoolDrainAttachedMember
        | CreateProviderError::AccessRevoked
        | CreateProviderError::SkillUpgradeRefused
        | CreateProviderError::OperationIdentityConflict
        | CreateProviderError::AtCapacity
        | CreateProviderError::Unsupported
        | CreateProviderError::RuntimeContractMismatch
        | CreateProviderError::RuntimeTargetStartupExited => result is LogFatal,
    }
}

}
