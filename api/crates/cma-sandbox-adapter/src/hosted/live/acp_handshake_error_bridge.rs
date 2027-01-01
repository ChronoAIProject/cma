use super::{AdapterError, HostedAgentOpenSettings};
use crate::ingress_budget::diagnostic::text;
use cma_sandbox_adapter::acp_handshake_settings::handshake_settings_allowed;
use cma_sandbox_adapter::hosted_handshake_errors::{
    protected_setup_error, SetupError, SetupErrorDisposition, EXISTING_TOOL_SETUP_UNCONFIRMED,
};

/// Keep protected runtime diagnostics out of the setup failure.
/// Preserve the original typed refusal where the established policy requires it.
// formal: blocked — Map the actual Layer 3 error and render only the safe category and phase. | Layer 3 AdapterError and ingress diagnostic renderer | Apply protected_setup_error to an exhaustive projection of the actual error, preserving the original value for the five pass-through cases. | protected_setup_maps_all_raw_errors_and_keeps_preserved_payloads
pub(super) fn protected_setup_failure(error: AdapterError, phase: &'static str) -> AdapterError {
    let tag = match &error {
        AdapterError::AccessRevoked => SetupError::AccessRevoked,
        AdapterError::StaleFence { .. } => SetupError::StaleFence,
        AdapterError::InputAuthorityUnavailable(_) => SetupError::InputAuthorityUnavailable,
        AdapterError::PromptNotWritten(_) => SetupError::PromptNotWritten,
        AdapterError::Unavailable(_) => SetupError::Unavailable,
        AdapterError::RuntimeStartupHold(_) => SetupError::RuntimeStartupHold,
        AdapterError::NativePoolDefinitionAbsent { .. } => SetupError::NativePoolDefinitionAbsent,
        AdapterError::NativeClaimNotReady(_) => SetupError::NativeClaimNotReady,
        AdapterError::Rejected(_) => SetupError::Rejected,
        AdapterError::InitializeWorkspaceDiscarded(_) => SetupError::InitializeWorkspaceDiscarded,
        AdapterError::SkillUpgradeRefused(_) => SetupError::SkillUpgradeRefused,
        AdapterError::AdmittedSandboxSpecDrift => SetupError::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolBindingUidMismatch => SetupError::NativePoolBindingUidMismatch,
        AdapterError::NativePoolTargetWatermarkDrift => SetupError::NativePoolTargetWatermarkDrift,
        AdapterError::NativePoolTargetSuperseded => SetupError::NativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim => SetupError::NativePoolDrainUnrecordedClaim,
        AdapterError::NativePoolDrainAttachedMember => SetupError::NativePoolDrainAttachedMember,
        AdapterError::NativePoolConfigurationDrift => SetupError::NativePoolConfigurationDrift,
        AdapterError::DesktopStarting => SetupError::DesktopStarting,
        AdapterError::DesktopFailed => SetupError::DesktopFailed,
        AdapterError::OperationIdentityConflict(_) => SetupError::OperationIdentityConflict,
        AdapterError::RuntimeLedgerHold(_) => SetupError::RuntimeLedgerHold,
        AdapterError::RuntimeCapacity(_) => SetupError::RuntimeCapacity,
        AdapterError::TransactionCleanupCapacityExhausted => SetupError::TransactionCleanupCapacityExhausted,
        AdapterError::AtCapacity(_) => SetupError::AtCapacity,
        AdapterError::Unsupported(_) => SetupError::Unsupported,
        AdapterError::RuntimeContractMismatch(_) => SetupError::RuntimeContractMismatch,
        AdapterError::RuntimeTargetStartupExited(_) => SetupError::RuntimeTargetStartupExited,
    };
    let category = match protected_setup_error(tag) {
        SetupErrorDisposition::Preserve => return error,
        SetupErrorDisposition::InputAuthorityUnavailable => AdapterError::InputAuthorityUnavailable,
        SetupErrorDisposition::PromptNotWritten => AdapterError::PromptNotWritten,
        SetupErrorDisposition::Unavailable => AdapterError::Unavailable,
        SetupErrorDisposition::Rejected => AdapterError::Rejected,
        SetupErrorDisposition::OperationIdentityConflict => AdapterError::OperationIdentityConflict,
        SetupErrorDisposition::RuntimeLedgerHold => AdapterError::RuntimeLedgerHold,
        SetupErrorDisposition::AtCapacity => AdapterError::AtCapacity,
        SetupErrorDisposition::Unsupported => AdapterError::Unsupported,
    };
    crate::ingress_budget::diagnostic::make_preserving_category(
        category,
        format_args!("channel tool session setup did not complete (phase: {phase})"),
    )
}

// formal: blocked — Build the original fixed setup refusal. | Layer 3 diagnostic text storage | Use the same fixed Adapter diagnostic without incoming text. | protected_setup_maps_all_raw_errors_and_keeps_preserved_payloads
pub(super) fn unconfirmed_setup() -> AdapterError {
    // An earlier initialize/open can have succeeded after its reply was lost.
    // Missing confirmation is not evidence that this runtime lacks an ability.
    // Without a known identity and a supported exact completion proof there is
    // no safe automatic recovery. Never create a substitute session or loop
    // indefinitely while the undispatched creation input remains queued.
    AdapterError::Rejected(text(EXISTING_TOOL_SETUP_UNCONFIRMED))
}

// formal: blocked — Validate the original settings and preserve the single diagnostic. | Layer 3 settings and ingress diagnostic allocation | Pass the actual directory, mode and recovery sequence with the original refresh and prompt presence to handshake_settings_allowed. | actual_handshake_settings_preserve_the_original_error
pub(super) fn validate_settings(
    cwd: &str,
    settings: &HostedAgentOpenSettings,
) -> crate::Result<()> {
    if !handshake_settings_allowed(
        cwd,
        settings.permission_mode.as_deref(),
        settings.recovered_context_sequence,
        settings.context_refresh.is_some(),
        settings.recovered_prompt.is_some(),
    ) {
        return Err(AdapterError::Rejected(text(
            "ACP working directory or permission mode is invalid",
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "acp_handshake_error_tests.rs"]
mod error_tests;

#[cfg(test)]
#[test]
fn protected_setup_preserves_stale_fence() {
    let refusal = AdapterError::StaleFence { current_fence: 13 };
    assert_eq!(protected_setup_failure(refusal.clone(), "setup"), refusal);
    assert_eq!(
        crate::reopen_diagnostics::error_kind(&refusal),
        "stale_fence"
    );
}
