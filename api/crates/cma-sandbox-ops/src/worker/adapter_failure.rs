use layer2_core::sandbox::work_retry::WorkRetryFailure;
use layer3_adapter::AdapterError;

use super::{failure::WorkerFailure, failure_rules};

// formal: blocked — Match legacy provider errors and emit the original bounded failure; replacement, claim, and startup choices use proved rules | failure_worker::adapter_claim_rule
pub fn adapter_failure(error: AdapterError) -> WorkerFailure {
    let runtime_replaced = matches!(&error, AdapterError::Unavailable(detail)
        if crate::work_retry::replaced_runtime(detail));
    let failure = match &error {
        stale @ AdapterError::StaleFence { .. } => {
            WorkerFailure::new("stale_fence", &stale.to_string(), false)
        }
        AdapterError::AccessRevoked => {
            WorkerFailure::terminal_security("current runtime authority was revoked")
        }
        AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::PromptNotWritten(_)
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::Unavailable(_) => WorkerFailure::retryable(
            "runtime dependency unavailable",
        )
        .with_retry_kind(if runtime_replaced {
            WorkRetryFailure::ExternalAction
        } else {
            WorkRetryFailure::Transient
        }),
        AdapterError::NativeClaimNotReady(reason) => {
            use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
            let (detail, pending) = failure_rules::adapter_claim(
                *reason == NativeClaimGuardReason::Unschedulable,
                *reason == NativeClaimGuardReason::Pending,
            );
            let mut failure = WorkerFailure::retryable(detail);
            failure.native_claim_pending = pending;
            failure
        }
        AdapterError::RuntimeStartupHold(failure) => WorkerFailure::startup_hold(failure.class),
        AdapterError::RuntimeLedgerHold(_) => {
            WorkerFailure::retryable("runtime mutation ledger capacity requires recovery")
        }
        AdapterError::RuntimeCapacity(_) => WorkerFailure::retryable(
            "runtime_request_capacity_exhausted; admitted operation retained",
        ),
        AdapterError::TransactionCleanupCapacityExhausted => WorkerFailure::retryable(
            "transaction cleanup capacity exhausted; admitted operation retained",
        ),
        AdapterError::AtCapacity(_) => {
            WorkerFailure::resource_quota("requested sandbox capacity is unavailable")
        }
        AdapterError::Rejected(_)
        | AdapterError::InitializeWorkspaceDiscarded(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::RuntimeTargetStartupExited(_)
        | AdapterError::Unsupported(_) => {
            WorkerFailure::terminal_validation("runtime rejected the lifecycle operation")
        }
        AdapterError::RuntimeContractMismatch(_) => {
            WorkerFailure::terminal_security("runtime image contract was not admitted")
        }
    };
    tracing::warn!(
        error = %error,
        failure_class = failure.class,
        failure_detail = %failure.detail,
        retry_class = failure.retry_kind.label(),
        "agent-sandbox runtime operation failed"
    );
    failure
}
