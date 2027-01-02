//! Route a returned Create provider error without changing log or retry order.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_provider_failure_spec.rs");

/// Exact provider error tags; startup hold carries the observed consecutive count.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateProviderError {
    PromptNotWritten,
    InputAuthorityUnavailable,
    Unavailable,
    DesktopStarting,
    DesktopFailed,
    NativeClaimNotReady,
    Rejected,
    InitializeWorkspaceDiscarded,
    AdmittedSandboxSpecDrift,
    NativePoolConfigurationDrift,
    NativePoolBindingUidMismatch,
    NativePoolTargetWatermarkDrift,
    NativePoolTargetSuperseded,
    NativePoolDrainUnrecordedClaim,
    NativePoolDrainAttachedMember,
    NativePoolDefinitionAbsent,
    AccessRevoked,
    StaleFence,
    SkillUpgradeRefused,
    OperationIdentityConflict,
    RuntimeLedgerHold,
    RuntimeStartupHold(u32),
    AtCapacity,
    TransactionCleanupCapacityExhausted,
    RuntimeCapacity,
    Unsupported,
    RuntimeContractMismatch,
    RuntimeTargetStartupExited,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateProviderFailure {
    CustodyLost,
    Fatal,
    LogRetry,
    LogFatal,
}

/// Rule — Stale custody and an exhausted startup hold stop before logging; classify every other provider error with its original retry disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_provider_failure_result(error, start_limit, result)))]
pub fn provision_provider_failure(
    error: CreateProviderError,
    start_limit: u32,
) -> CreateProviderFailure {
    use CreateProviderError as Error;
    use CreateProviderFailure as Failure;
    match error {
        Error::StaleFence => Failure::CustodyLost,
        Error::RuntimeStartupHold(count) if count >= start_limit => Failure::Fatal,
        Error::RuntimeStartupHold(_) => Failure::LogRetry,
        Error::PromptNotWritten
        | Error::InputAuthorityUnavailable
        | Error::Unavailable
        | Error::NativeClaimNotReady
        | Error::NativePoolDefinitionAbsent
        | Error::RuntimeLedgerHold
        | Error::TransactionCleanupCapacityExhausted
        | Error::RuntimeCapacity => Failure::LogRetry,
        Error::DesktopStarting
        | Error::DesktopFailed
        | Error::Rejected
        | Error::InitializeWorkspaceDiscarded
        | Error::AdmittedSandboxSpecDrift
        | Error::NativePoolConfigurationDrift
        | Error::NativePoolBindingUidMismatch
        | Error::NativePoolTargetWatermarkDrift
        | Error::NativePoolTargetSuperseded
        | Error::NativePoolDrainUnrecordedClaim
        | Error::NativePoolDrainAttachedMember
        | Error::AccessRevoked
        | Error::SkillUpgradeRefused
        | Error::OperationIdentityConflict
        | Error::AtCapacity
        | Error::Unsupported
        | Error::RuntimeContractMismatch
        | Error::RuntimeTargetStartupExited => Failure::LogFatal,
    }
}
