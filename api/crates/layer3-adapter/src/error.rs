use cma_sandbox_contract::error::{AgentSkillUpgradeRefusal, InitializeWorkspaceFailureEvidence};
pub use cma_sandbox_contract::error::{RuntimeContractMismatch, RuntimeTargetStartupExit};

/// Convenient adapter result.
pub type Result<T> = std::result::Result<T, AdapterError>;

/// The capacity dimension shared by adapter implementations and upper layers.
/// This type carries no provider or transport vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCapacityKind {
    Stream,
    Request,
}

/// A provider-neutral adapter failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdapterError {
    /// A prompt was refused before its frame reached the transport writer.
    #[error("runtime prompt was not written: {0}")]
    PromptNotWritten(String),
    #[error("input authority temporarily unavailable: {0}")]
    InputAuthorityUnavailable(String),
    #[error("runtime unavailable: {0}")]
    Unavailable(String),
    #[error("the desktop is starting")]
    DesktopStarting,
    #[error("the desktop has stopped recovering")]
    DesktopFailed,
    /// A create readiness observation; it does not prove runtime loss or permit replacement.
    #[error("native claim is not ready: {0}")]
    NativeClaimNotReady(crate::agent_sandbox::NativeClaimGuardReason),
    #[error("runtime rejected request: {0}")]
    Rejected(String),
    #[error("runtime discarded Workspace initialization: {}", .0.reason)]
    InitializeWorkspaceDiscarded(InitializeWorkspaceFailureEvidence),
    /// The admitted identity is intact, but the provider's current spec differs.
    #[error("Sandbox spec differs from its admitted configuration")]
    AdmittedSandboxSpecDrift,
    #[error("native pool or template differs from its recorded configuration")]
    NativePoolConfigurationDrift,
    #[error("native pool binding UID changed")]
    NativePoolBindingUidMismatch,
    #[error("native pool target changed outside its watermark")]
    NativePoolTargetWatermarkDrift,
    #[error("native pool target generation was superseded")]
    NativePoolTargetSuperseded,
    #[error("native spare drain found an unrecorded or ambiguous Claim")]
    NativePoolDrainUnrecordedClaim,
    #[error("native spare drain found a retained or unproven Sandbox attached to the pool")]
    NativePoolDrainAttachedMember,
    #[error("recorded native definitions absent (pool={pool}, template={template})")]
    NativePoolDefinitionAbsent { pool: bool, template: bool },
    /// Current authority no longer permits the operation.
    #[error("current access authority was revoked")]
    AccessRevoked,
    /// Returned before receipt lookup when the runtime has newer authority.
    #[error("runtime authority fence is stale (current fence {current_fence})")]
    StaleFence { current_fence: u64 },
    #[error("skill upgrade refused: {0}")]
    SkillUpgradeRefused(AgentSkillUpgradeRefusal),
    #[error("runtime rejected conflicting operation identity: {0}")]
    OperationIdentityConflict(String),
    /// Reachable runtime whose retained mutation ledger cannot admit work.
    #[error("runtime ledger hold: {0}")]
    RuntimeLedgerHold(String),
    /// Repeated acknowledged startup failures; original work remains pending.
    #[error("runtime startup hold: {0}")]
    RuntimeStartupHold(crate::RuntimeStartupFailure),
    #[error("no capacity for the requested runtime: {0}")]
    AtCapacity(String),
    #[error("transaction cleanup capacity is exhausted")]
    TransactionCleanupCapacityExhausted,
    #[error(transparent)]
    RuntimeCapacity(#[from] crate::agent_sandbox::RuntimeCapacityFailure),
    #[error("runtime capability is not supported: {0}")]
    Unsupported(String),
    #[error(transparent)]
    RuntimeContractMismatch(#[from] RuntimeContractMismatch),
    /// Admitted target runtime container exited nonzero before becoming ready.
    #[error(transparent)]
    RuntimeTargetStartupExited(#[from] RuntimeTargetStartupExit),
}

impl AdapterError {
    /// These Create refusals have a closed dispatch right and cannot progress by retrying it.
    pub const CREATE_DISPATCH_EXHAUSTED: &str =
        "Create provider request was not sent after three attempts";
    pub const CREATE_DISPATCH_REFUSED: &str = "provider refused the original Create POST";

    // formal: blocked — Layer 3 AdapterError and Runtime Wire NativeClaimGuardReason bridge exercised through the CMA Cold Create caller. | sandbox::native_create::tests::cold_create_provider_failure_paces_only_the_running_pending_member
    #[must_use]
    pub fn is_native_create_running_member_pending(&self) -> bool {
        use crate::agent_sandbox::NativeClaimGuardReason;

        let Self::NativeClaimNotReady(reason) = self else {
            return false;
        };
        match reason {
            NativeClaimGuardReason::RunningMemberPending => true,
            NativeClaimGuardReason::Pending
            | NativeClaimGuardReason::TimedOut
            | NativeClaimGuardReason::Unschedulable
            | NativeClaimGuardReason::CrashLoop
            | NativeClaimGuardReason::ContainerBlocked
            | NativeClaimGuardReason::Restarting
            | NativeClaimGuardReason::Inactive => false,
        }
    }

    /// Decode the authenticated v4 fence refusal without conflating other conflicts.
    pub fn from_v4_conflict(status: http::StatusCode, body: &[u8]) -> Option<Self> {
        if status != http::StatusCode::CONFLICT {
            return None;
        }
        let crate::wire::v4::MutationRefusal::StaleFence { current_fence } =
            serde_json::from_slice(body).ok()?;
        Some(Self::StaleFence { current_fence })
    }

    pub(crate) fn is_native_pool_binding_hold(&self) -> bool {
        matches!(
            self,
            Self::NativePoolConfigurationDrift | Self::NativePoolDefinitionAbsent { .. }
        )
    }

    pub(crate) const NATIVE_HOME_IDENTITY_REFUSAL: &str =
        "native home identity changed or disappeared";

    #[must_use]
    pub fn is_native_home_identity_refusal(&self) -> bool {
        matches!(self, Self::Rejected(detail) if detail == Self::NATIVE_HOME_IDENTITY_REFUSAL)
    }

    /// Add diagnostic context without changing the failure category.
    #[must_use]
    pub fn context(self, context: &str) -> Self {
        self.context_formatted(format_args!("{context}"))
    }

    pub(crate) fn context_formatted(self, detail: std::fmt::Arguments<'_>) -> Self {
        use crate::ingress_budget::diagnostic::context;
        match self {
            Self::PromptNotWritten(message) => context(Self::PromptNotWritten, message, detail),
            Self::InputAuthorityUnavailable(message) => {
                context(Self::InputAuthorityUnavailable, message, detail)
            }
            Self::Unavailable(message) => context(Self::Unavailable, message, detail),
            desktop @ (Self::DesktopStarting | Self::DesktopFailed) => desktop,
            held @ Self::RuntimeStartupHold(_) => held,
            guarded @ Self::NativeClaimNotReady(_) => guarded,
            Self::Rejected(message) => context(Self::Rejected, message, detail),
            discarded @ Self::InitializeWorkspaceDiscarded(_) => discarded,
            Self::AdmittedSandboxSpecDrift => Self::AdmittedSandboxSpecDrift,
            Self::NativePoolConfigurationDrift => Self::NativePoolConfigurationDrift,
            Self::NativePoolBindingUidMismatch => Self::NativePoolBindingUidMismatch,
            Self::NativePoolTargetWatermarkDrift => Self::NativePoolTargetWatermarkDrift,
            Self::NativePoolTargetSuperseded => Self::NativePoolTargetSuperseded,
            Self::NativePoolDrainUnrecordedClaim => Self::NativePoolDrainUnrecordedClaim,
            Self::NativePoolDrainAttachedMember => Self::NativePoolDrainAttachedMember,
            absent @ Self::NativePoolDefinitionAbsent { .. } => absent,
            Self::AccessRevoked => Self::AccessRevoked,
            stale @ Self::StaleFence { .. } => stale,
            refusal @ Self::SkillUpgradeRefused(_) => refusal,
            Self::OperationIdentityConflict(message) => {
                context(Self::OperationIdentityConflict, message, detail)
            }
            Self::RuntimeLedgerHold(message) => context(Self::RuntimeLedgerHold, message, detail),
            capacity @ Self::RuntimeCapacity(_) => capacity,
            Self::TransactionCleanupCapacityExhausted => Self::TransactionCleanupCapacityExhausted,
            Self::AtCapacity(message) => context(Self::AtCapacity, message, detail),
            Self::Unsupported(message) => context(Self::Unsupported, message, detail),
            mismatch @ Self::RuntimeContractMismatch(_) => mismatch,
            exited @ Self::RuntimeTargetStartupExited(_) => exited,
        }
    }

    /// The runtime is unreachable or held at startup. Physical finality requires
    /// independent evidence of exact provider absence.
    #[must_use]
    pub fn is_runtime_loss(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::RuntimeStartupHold(_))
    }

    pub(crate) fn unexpected_reply(operation: &str) -> Self {
        crate::ingress_budget::diagnostic::make_preserving_category(
            Self::Rejected,
            format_args!(
                "runtime returned a reply for a different operation while handling {operation}"
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::AdapterError;

    #[test]
    fn access_revoked_keeps_its_type_after_diagnostic_context() {
        let error = AdapterError::AccessRevoked
            .context("credential issuance")
            .context("current authority");
        assert_eq!(error, AdapterError::AccessRevoked);
        assert!(!error.is_runtime_loss());
    }

    #[test]
    fn workspace_discard_keeps_its_receipt_after_diagnostic_context() {
        let error = AdapterError::InitializeWorkspaceDiscarded(
            crate::wire::v4::InitializeWorkspaceFailureEvidence {
                rt_op_id: "a".repeat(64),
                workspace_id: "workspace-1".into(),
                name: "workspace".into(),
                authority_fence: 7,
                reason: "staging discarded".into(),
            },
        );
        assert_eq!(error.clone().context("workspace setup"), error);
        assert_eq!(
            crate::reopen_diagnostics::error_kind(&error),
            "workspace_initialize_discarded"
        );
        assert!(!error.is_runtime_loss());
    }

    #[test]
    fn target_startup_exit_keeps_its_type_after_diagnostic_context() {
        let error = AdapterError::RuntimeTargetStartupExited(super::RuntimeTargetStartupExit {
            sandbox_uid: "sbx-uid-1".into(),
            pod_uid: "pod-uid-1".into(),
            generation: 6,
            target_image: format!("registry.example/runtime@sha256:{}", "b".repeat(64)),
            container_id: format!("containerd://{}", "a".repeat(64)),
            exit_code: 2,
            reason: Some("Error".into()),
        });
        assert_eq!(error.clone().context("target boot"), error);
        assert_eq!(
            crate::reopen_diagnostics::error_kind(&error),
            "runtime_target_startup_exited"
        );
        assert!(!error.is_runtime_loss());
    }
}

impl From<cma_runtime_wire::runtime_failure::WireValueError> for AdapterError {
    fn from(error: cma_runtime_wire::runtime_failure::WireValueError) -> Self {
        use cma_runtime_wire::runtime_failure::WireValueError;
        match error {
            WireValueError::Rejected(detail) => Self::Rejected(detail),
            WireValueError::Unavailable(detail) => Self::Unavailable(detail),
        }
    }
}
