//! Interpret provider verification and funding settlement for a retained Pause.

use super::PhaseBError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_effect_receipts_spec.rs");

/// The exact tag of the Layer 3 error returned by Suspend verification.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseVerificationError {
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
    RuntimeStartupHold,
    AtCapacity,
    TransactionCleanupCapacityExhausted,
    RuntimeCapacity,
    Unsupported,
    RuntimeContractMismatch,
    RuntimeTargetStartupExited,
}

/// Rule — Require provider confirmation before retaining the exact runtime and Home, and distinguish lost custody, retry and fatal refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_verify_suspended_result(observed, runtime, home, retry_delay, result)))]
pub fn pause_verify_suspended<Runtime, Home, Delay, Wake>(
    observed: Result<(), PauseVerificationError>,
    runtime: Runtime,
    home: Home,
    retry_delay: Delay,
) -> Result<(Runtime, Home), PhaseBError<Delay, Wake>> {
    use PauseVerificationError as Failure;

    match observed {
        Ok(()) => Ok((runtime, home)),
        Err(Failure::StaleFence) => Err(PhaseBError::CustodyLost),
        Err(
            Failure::Unavailable
            | Failure::InputAuthorityUnavailable
            | Failure::NativeClaimNotReady
            | Failure::TransactionCleanupCapacityExhausted,
        ) => Err(PhaseBError::RetryAfter(retry_delay)),
        Err(_) => Err(PhaseBError::Fatal),
    }
}

/// Rule — Keep a successful funding settlement and apply the existing Pause retry delay to every settlement failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_settle_funding_result(observed, retry_delay, result)))]
pub fn pause_settle_funding<Error, Delay, Wake>(
    observed: Result<(), Error>,
    retry_delay: Delay,
) -> Result<(), PhaseBError<Delay, Wake>> {
    match observed {
        Ok(()) => Ok(()),
        Err(_) => Err(PhaseBError::RetryAfter(retry_delay)),
    }
}
