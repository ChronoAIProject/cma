verus! {

pub open spec fn protected_setup_error_rule(error: SetupError, disposition: SetupErrorDisposition) -> bool {
    match disposition {
        SetupErrorDisposition::Preserve => error is AccessRevoked
            || error is StaleFence || error is NativeClaimNotReady || error is RuntimeCapacity
            || error is TransactionCleanupCapacityExhausted,
        SetupErrorDisposition::InputAuthorityUnavailable => error is InputAuthorityUnavailable,
        SetupErrorDisposition::PromptNotWritten => error is PromptNotWritten,
        SetupErrorDisposition::Unavailable => error is Unavailable
            || error is RuntimeStartupHold || error is NativePoolDefinitionAbsent,
        SetupErrorDisposition::OperationIdentityConflict => error is OperationIdentityConflict,
        SetupErrorDisposition::RuntimeLedgerHold => error is RuntimeLedgerHold,
        SetupErrorDisposition::AtCapacity => error is AtCapacity,
        SetupErrorDisposition::Unsupported => error is Unsupported,
        SetupErrorDisposition::Rejected => error is Rejected || error is InitializeWorkspaceDiscarded
            || error is SkillUpgradeRefused || error is AdmittedSandboxSpecDrift
            || error is NativePoolBindingUidMismatch || error is NativePoolTargetWatermarkDrift
            || error is NativePoolTargetSuperseded || error is NativePoolDrainUnrecordedClaim
            || error is NativePoolDrainAttachedMember || error is NativePoolConfigurationDrift
            || error is DesktopStarting || error is DesktopFailed || error is RuntimeContractMismatch
            || error is RuntimeTargetStartupExited,
    }
}

}
