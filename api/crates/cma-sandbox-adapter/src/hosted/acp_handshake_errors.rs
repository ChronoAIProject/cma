//! Select how a protected ACP setup failure crosses the diagnostic boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_handshake_errors_spec.rs");

pub const EXISTING_TOOL_SETUP_UNCONFIRMED: &str =
    "existing conversation tool setup cannot be confirmed";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    AccessRevoked,
    StaleFence,
    InputAuthorityUnavailable,
    PromptNotWritten,
    Unavailable,
    RuntimeStartupHold,
    NativePoolDefinitionAbsent,
    NativeClaimNotReady,
    Rejected,
    InitializeWorkspaceDiscarded,
    SkillUpgradeRefused,
    AdmittedSandboxSpecDrift,
    NativePoolBindingUidMismatch,
    NativePoolTargetWatermarkDrift,
    NativePoolTargetSuperseded,
    NativePoolDrainUnrecordedClaim,
    NativePoolDrainAttachedMember,
    NativePoolConfigurationDrift,
    DesktopStarting,
    DesktopFailed,
    OperationIdentityConflict,
    RuntimeLedgerHold,
    RuntimeCapacity,
    TransactionCleanupCapacityExhausted,
    AtCapacity,
    Unsupported,
    RuntimeContractMismatch,
    RuntimeTargetStartupExited,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupErrorDisposition {
    Preserve,
    InputAuthorityUnavailable,
    PromptNotWritten,
    Unavailable,
    Rejected,
    OperationIdentityConflict,
    RuntimeLedgerHold,
    AtCapacity,
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_spec(disposition => ensures protected_setup_error_rule(error, disposition)))]
pub fn protected_setup_error(error: SetupError) -> SetupErrorDisposition {
    match error {
        SetupError::AccessRevoked
        | SetupError::StaleFence
        | SetupError::NativeClaimNotReady
        | SetupError::RuntimeCapacity
        | SetupError::TransactionCleanupCapacityExhausted => SetupErrorDisposition::Preserve,
        SetupError::InputAuthorityUnavailable => SetupErrorDisposition::InputAuthorityUnavailable,
        SetupError::PromptNotWritten => SetupErrorDisposition::PromptNotWritten,
        SetupError::Unavailable
        | SetupError::RuntimeStartupHold
        | SetupError::NativePoolDefinitionAbsent => SetupErrorDisposition::Unavailable,
        SetupError::OperationIdentityConflict => SetupErrorDisposition::OperationIdentityConflict,
        SetupError::RuntimeLedgerHold => SetupErrorDisposition::RuntimeLedgerHold,
        SetupError::AtCapacity => SetupErrorDisposition::AtCapacity,
        SetupError::Unsupported => SetupErrorDisposition::Unsupported,
        SetupError::Rejected
        | SetupError::InitializeWorkspaceDiscarded
        | SetupError::SkillUpgradeRefused
        | SetupError::AdmittedSandboxSpecDrift
        | SetupError::NativePoolBindingUidMismatch
        | SetupError::NativePoolTargetWatermarkDrift
        | SetupError::NativePoolTargetSuperseded
        | SetupError::NativePoolDrainUnrecordedClaim
        | SetupError::NativePoolDrainAttachedMember
        | SetupError::NativePoolConfigurationDrift
        | SetupError::DesktopStarting
        | SetupError::DesktopFailed
        | SetupError::RuntimeContractMismatch
        | SetupError::RuntimeTargetStartupExited => SetupErrorDisposition::Rejected,
    }
}
