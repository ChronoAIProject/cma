use layer2_core::sandbox::work_retry::WorkRetryFailure;
use layer3_adapter::AdapterError;

use super::WorkerFailure;

pub(in crate::sandbox::worker) fn adapter_failure(error: AdapterError) -> WorkerFailure {
    let external = matches!(&error, AdapterError::Unavailable(detail)
        if crate::sandbox::work_retry::replaced_runtime(detail));
    let failure = match &error {
        stale @ AdapterError::StaleFence { .. } => {
            WorkerFailure::new("stale_fence", &stale.to_string(), false)
        }
        AdapterError::RuntimePodAuthorityLost => {
            WorkerFailure::new("runtime_pod_authority_lost", &error.to_string(), false)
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
        .with_retry_kind(if external {
            WorkRetryFailure::ExternalAction
        } else {
            WorkRetryFailure::Transient
        }),
        AdapterError::NativeClaimNotReady(reason) => {
            use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
            let detail = if *reason == NativeClaimGuardReason::Unschedulable {
                "runtime pod could not be scheduled; original identity retained"
            } else {
                "native claim is not ready; original identity retained"
            };
            let mut failure = WorkerFailure::retryable(detail);
            failure.native_claim_pending = *reason == NativeClaimGuardReason::Pending;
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
