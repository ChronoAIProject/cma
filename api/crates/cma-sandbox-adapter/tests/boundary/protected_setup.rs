use cma_sandbox_adapter::hosted_handshake_errors::{
    protected_setup_error, SetupError, SetupErrorDisposition,
};

#[test]
fn all_protected_error_variants_keep_their_original_disposition() {
    use SetupError as Error;
    use SetupErrorDisposition as Disposition;
    let cases = [
        (Error::AccessRevoked, Disposition::Preserve),
        (Error::StaleFence, Disposition::Preserve),
        (Error::NativeClaimNotReady, Disposition::Preserve),
        (Error::RuntimeCapacity, Disposition::Preserve),
        (Error::TransactionCleanupCapacityExhausted, Disposition::Preserve),
        (Error::InputAuthorityUnavailable, Disposition::InputAuthorityUnavailable),
        (Error::PromptNotWritten, Disposition::PromptNotWritten),
        (Error::Unavailable, Disposition::Unavailable),
        (Error::RuntimeStartupHold, Disposition::Unavailable),
        (Error::NativePoolDefinitionAbsent, Disposition::Unavailable),
        (Error::Rejected, Disposition::Rejected),
        (Error::InitializeWorkspaceDiscarded, Disposition::Rejected),
        (Error::SkillUpgradeRefused, Disposition::Rejected),
        (Error::AdmittedSandboxSpecDrift, Disposition::Rejected),
        (Error::NativePoolBindingUidMismatch, Disposition::Rejected),
        (Error::NativePoolTargetWatermarkDrift, Disposition::Rejected),
        (Error::NativePoolTargetSuperseded, Disposition::Rejected),
        (Error::NativePoolDrainUnrecordedClaim, Disposition::Rejected),
        (Error::NativePoolDrainAttachedMember, Disposition::Rejected),
        (Error::NativePoolConfigurationDrift, Disposition::Rejected),
        (Error::DesktopStarting, Disposition::Rejected),
        (Error::DesktopFailed, Disposition::Rejected),
        (Error::RuntimeContractMismatch, Disposition::Rejected),
        (Error::RuntimeTargetStartupExited, Disposition::Rejected),
        (Error::OperationIdentityConflict, Disposition::OperationIdentityConflict),
        (Error::RuntimeLedgerHold, Disposition::RuntimeLedgerHold),
        (Error::AtCapacity, Disposition::AtCapacity),
        (Error::Unsupported, Disposition::Unsupported),
    ];
    for (error, expected) in cases {
        assert_eq!(protected_setup_error(error), expected, "{error:?}");
    }
}
