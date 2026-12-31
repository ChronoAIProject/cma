//! Translate the provider's actual quiescence refusal into the existing Store route.

use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;

use crate::recovery_quiescence_error_rules::{
    quiescence_provider_transient, QuiescenceProviderFailure,
};

// formal: blocked — Project each actual AdapterError and construct the existing Store refusal. | AdapterError and SandboxStoreError | quiescence_provider_transient | recovery_quiescence_error::all_provider_errors_keep_the_original_quiescence_result
pub fn recovery_failure(error: AdapterError) -> SandboxStoreError {
    let failure = match error {
        AdapterError::NativeClaimNotReady(_) => QuiescenceProviderFailure::NativeClaimNotReady,
        AdapterError::RuntimeStartupHold(_) => QuiescenceProviderFailure::RuntimeStartupHold,
        AdapterError::Unavailable(_) => QuiescenceProviderFailure::Unavailable,
        AdapterError::RuntimeCapacity(_) => QuiescenceProviderFailure::RuntimeCapacity,
        AdapterError::TransactionCleanupCapacityExhausted => {
            QuiescenceProviderFailure::TransactionCleanupCapacityExhausted
        }
        AdapterError::AtCapacity(_) => QuiescenceProviderFailure::AtCapacity,
        AdapterError::InputAuthorityUnavailable(_) => {
            QuiescenceProviderFailure::InputAuthorityUnavailable
        }
        AdapterError::PromptNotWritten(_) => QuiescenceProviderFailure::PromptNotWritten,
        AdapterError::RuntimeLedgerHold(_) => QuiescenceProviderFailure::RuntimeLedgerHold,
        AdapterError::Rejected(_)
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::AccessRevoked
        | AdapterError::StaleFence { .. }
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::Unsupported(_)
        | AdapterError::RuntimeContractMismatch(_)
        | AdapterError::RuntimeTargetStartupExited(_) => QuiescenceProviderFailure::Other,
    };
    if quiescence_provider_transient(failure) {
        SandboxStoreError::Unavailable("original runtime quiescence is incomplete".into())
    } else {
        SandboxStoreError::Corrupt(
            "original runtime recovery evidence requires external action".into(),
        )
    }
}
