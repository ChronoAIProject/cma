//! Map dependency failures without changing their durable diagnostics.
use super::*;

// formal: blocked — Legacy dependency error variant and closed refusal projection; replacement retry class uses exact proved text | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn adapter_failure(error: AdapterError) -> WorkerFailure {
    match error {
        stale @ AdapterError::StaleFence { .. } => {
            WorkerFailure::terminal("stale_fence", stale.to_string())
        }
        AdapterError::AccessRevoked => WorkerFailure::terminal(
            "agent_access_revoked",
            "current runtime authority was revoked",
        ),
        AdapterError::InputAuthorityUnavailable(detail)
        | AdapterError::PromptNotWritten(detail)
        | AdapterError::Unavailable(detail) => {
            let replacement = crate::work_retry::replaced_runtime(&detail);
            let mut failure = WorkerFailure::retryable("agent_runtime_unavailable", detail);
            if replacement {
                failure.retry_kind = WorkRetryFailure::ExternalAction;
            }
            failure
        }
        error @ AdapterError::NativePoolDefinitionAbsent { .. } => {
            WorkerFailure::retryable("agent_runtime_unavailable", error.to_string())
        }
        AdapterError::NativeClaimNotReady(reason) => {
            WorkerFailure::retryable("agent_runtime_not_ready", reason.to_string())
        }
        AdapterError::RuntimeStartupHold(_) => WorkerFailure::retryable(
            layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD,
            layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
        ),
        AdapterError::RuntimeLedgerHold(_) => WorkerFailure::retryable(
            layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD,
            layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD_DETAIL,
        ),
        AdapterError::SkillUpgradeRefused(reason) => {
            WorkerFailure::terminal(reason.code(), reason.to_string())
        }
        AdapterError::RuntimeCapacity(capacity) => {
            // Local pressure is recoverable. Never terminalize an admitted reopen
            // or discard its receipt merely because a process is full.
            WorkerFailure::retryable("agent_runtime_unavailable", capacity.to_string())
        }
        AdapterError::TransactionCleanupCapacityExhausted => WorkerFailure::retryable(
            "agent_runtime_unavailable",
            "transaction cleanup capacity is exhausted",
        ),
        AdapterError::AtCapacity(detail) => WorkerFailure::terminal("agent_resource_quota", detail),
        AdapterError::Rejected(detail) | AdapterError::OperationIdentityConflict(detail) => {
            WorkerFailure::terminal("agent_runtime_rejected", detail)
        }
        AdapterError::InitializeWorkspaceDiscarded(_) => WorkerFailure::terminal(
            "agent_runtime_rejected",
            "runtime returned a Workspace initialization refusal",
        ),
        error @ (AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::RuntimeTargetStartupExited(_)) => {
            WorkerFailure::terminal("agent_runtime_rejected", error.to_string())
        }
        AdapterError::Unsupported(detail) => {
            WorkerFailure::terminal("agent_runtime_unsupported", detail)
        }
        AdapterError::RuntimeContractMismatch(error) => {
            WorkerFailure::terminal("agent_runtime_contract_mismatch", error.to_string())
        }
    }
}

// formal: blocked — Legacy dependency error variant and closed refusal projection; replacement retry class uses exact proved text | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn cleanup_failure(error: layer3_adapter::AdapterError) -> WorkerFailure {
    if matches!(
        error,
        AdapterError::StaleFence { .. }
            | AdapterError::RuntimeLedgerHold(_)
            | AdapterError::RuntimeStartupHold(_)
    ) {
        adapter_failure(error)
    } else {
        let replacement = matches!(&error, AdapterError::Unavailable(detail)
            if crate::work_retry::replaced_runtime(detail));
        let mut failure = WorkerFailure::retryable("agent_cleanup_unavailable", error.to_string());
        if replacement {
            failure.retry_kind = WorkRetryFailure::ExternalAction;
        }
        failure
    }
}

// formal: blocked — Legacy dependency error variant and closed refusal projection; replacement retry class uses exact proved text | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn skill_failure(error: AgentSkillResolutionError) -> WorkerFailure {
    match error {
        AgentSkillResolutionError::Unavailable(detail) => {
            WorkerFailure::retryable("agent_skill_source_unavailable", detail)
        }
        AgentSkillResolutionError::NotFound(detail) => {
            WorkerFailure::terminal("agent_skill_not_found", detail)
        }
        AgentSkillResolutionError::Invalid(detail) => {
            WorkerFailure::terminal("agent_skill_invalid", detail)
        }
    }
}

// formal: blocked — Legacy dependency error variant and closed refusal projection; replacement retry class uses exact proved text | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn parent_store_failure(error: SandboxStoreError) -> WorkerFailure {
    match error {
        SandboxStoreError::Unavailable(detail) => {
            WorkerFailure::retryable("agent_store_unavailable", detail)
        }
        SandboxStoreError::TransactionCleanupCapacityExhausted => {
            WorkerFailure::retryable("agent_store_unavailable", error.to_string())
        }
        error => WorkerFailure::terminal("agent_parent_corrupt", error.to_string()),
    }
}

// formal: blocked — Legacy dependency error variant and closed refusal projection; replacement retry class uses exact proved text | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn missing_parent() -> WorkerFailure {
    WorkerFailure::terminal("agent_parent_missing", "an agent parent record is missing")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_capacity_keeps_admitted_work_recoverable_with_stable_detail() {
        use layer3_adapter::agent_sandbox::{
            RuntimeCapacityFailure, RuntimeCapacityReason, RuntimePermitKind, RuntimeWorkloadClass,
        };
        for class in [
            RuntimeWorkloadClass::Ordinary,
            RuntimeWorkloadClass::Continuity,
            RuntimeWorkloadClass::Control,
        ] {
            for kind in [RuntimePermitKind::Stream, RuntimePermitKind::Request] {
                let capacity = RuntimeCapacityFailure {
                    kind,
                    class,
                    reason: RuntimeCapacityReason::Exhausted,
                };
                let failure = adapter_failure(AdapterError::RuntimeCapacity(capacity));
                assert!(failure.retryable);
                assert_eq!(failure.typed().class, "agent_runtime_unavailable");
                assert!(failure.typed().detail.starts_with(capacity.code()));
            }
        }
    }

    #[test]
    fn access_revocation_preserves_terminal_diagnostics_and_retry_policy() {
        let failure = adapter_failure(AdapterError::AccessRevoked.context("open conversation"));
        assert_eq!(failure.typed().class, "agent_access_revoked");
        assert_eq!(
            failure.typed().detail,
            "current runtime authority was revoked"
        );
        assert!(!failure.retryable);
        assert_eq!(failure.retry_kind, WorkRetryFailure::ExternalAction);

        let ordinary = adapter_failure(AdapterError::Unavailable("network".into()));
        assert_eq!(ordinary.typed().class, "agent_runtime_unavailable");
        assert_eq!(ordinary.typed().detail, "network");
        assert!(ordinary.retryable);
        assert_eq!(ordinary.retry_kind, WorkRetryFailure::Transient);
    }

    #[test]
    fn work_retry_classification_preserves_diagnostics_and_terminal_semantics() {
        for message in [
            "bound runtime process was replaced; durable recovery is pending",
            "retiring native runtime process was replaced",
        ] {
            for failure in [
                adapter_failure(AdapterError::Unavailable(message.into())),
                cleanup_failure(AdapterError::Unavailable(message.into())),
            ] {
                assert_eq!(failure.retry_kind, WorkRetryFailure::ExternalAction);
                assert!(failure.retryable);
                assert!(failure.detail.contains(message));
            }
        }
        assert_eq!(
            adapter_failure(AdapterError::Unavailable("network".into())).retry_kind,
            WorkRetryFailure::Transient
        );
        assert!(!adapter_failure(AdapterError::Rejected("refused".into())).retryable);
        assert_eq!(
            adapter_failure(AdapterError::RuntimeLedgerHold("hold".into())).retry_kind,
            WorkRetryFailure::Transient
        );
    }
}
