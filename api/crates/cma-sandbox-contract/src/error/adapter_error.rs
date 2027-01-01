use std::{fmt, future::Future};

use cma_runtime_wire::{
    runtime_failure::{capacity::RuntimeCapacityFailure, NativeClaimGuardReason, WireValueError},
    wire::v4::MutationRefusal,
};

use super::{
    AgentSkillUpgradeRefusal, InitializeWorkspaceFailureEvidence, RuntimeContractMismatch,
    RuntimeStartupFailure, RuntimeTargetStartupExit,
};

/// Convenient adapter result.
pub type Result<T> = std::result::Result<T, AdapterError>;

// Active only within the original adapter-owned diagnostic operation.
type DiagnosticFormatter = for<'a> fn(fmt::Arguments<'a>) -> Option<String>;

tokio::task_local! {
    static DIAGNOSTIC_FORMATTER: DiagnosticFormatter;
}

#[doc(hidden)]
// formal: no decision — Poll the supplied future under its existing diagnostic formatter.
pub fn scope_diagnostic_formatter<F: Future>(
    formatter: DiagnosticFormatter,
    future: F,
) -> impl Future<Output = F::Output> {
    DIAGNOSTIC_FORMATTER.scope(formatter, future)
}

// formal: blocked — Use the original scoped formatter when present, including refusal. | Tokio task-local and Rust formatting | Outside a scope use the original unbounded format; inside, return the scope's exact result. | ingress_budget::diagnostic::context_tests::context_pressure_preserves_the_original_runtime_category_and_detail
fn diagnostic_text(detail: fmt::Arguments<'_>) -> Option<String> {
    match DIAGNOSTIC_FORMATTER.try_with(|format| format(detail)) {
        Ok(observed) => observed,
        Err(_) => Some(fmt::format(detail)),
    }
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
    NativeClaimNotReady(NativeClaimGuardReason),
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
    RuntimeStartupHold(RuntimeStartupFailure),
    #[error("no capacity for the requested runtime: {0}")]
    AtCapacity(String),
    #[error("transaction cleanup capacity is exhausted")]
    TransactionCleanupCapacityExhausted,
    #[error(transparent)]
    RuntimeCapacity(#[from] RuntimeCapacityFailure),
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

    /// Decode the authenticated v4 fence refusal without conflating other conflicts.
    // formal: blocked — Decode only the authenticated conflict's exact stale-fence evidence. | HTTP status and Serde JSON | Preserve the status, variant and current fence. | fence_conflict_requires_exact_status_and_wire_body
    pub fn from_v4_conflict(status: http::StatusCode, body: &[u8]) -> Option<Self> {
        if status != http::StatusCode::CONFLICT {
            return None;
        }
        let MutationRefusal::StaleFence { current_fence } = serde_json::from_slice(body).ok()?;
        Some(Self::StaleFence { current_fence })
    }

    #[doc(hidden)]
    // formal: open — Admit only the two exact native-pool configuration hold variants.
    pub fn is_native_pool_binding_hold(&self) -> bool {
        matches!(
            self,
            Self::NativePoolConfigurationDrift | Self::NativePoolDefinitionAbsent { .. }
        )
    }

    #[doc(hidden)]
    pub const NATIVE_HOME_IDENTITY_REFUSAL: &str =
        "native home identity changed or disappeared";

    #[must_use]
    // formal: open — Match the exact native Home identity refusal without changing its category.
    pub fn is_native_home_identity_refusal(&self) -> bool {
        matches!(self, Self::Rejected(detail) if detail == Self::NATIVE_HOME_IDENTITY_REFUSAL)
    }

    /// Add diagnostic context without changing the failure category.
    #[must_use]
    // formal: no decision — Pass the original borrowed context to the formatting path.
    pub fn context(self, context: &str) -> Self {
        self.context_formatted(format_args!("{context}"))
    }

    #[doc(hidden)]
    // formal: open — Preserve each non-text category and retain the original text on diagnostic refusal.
    pub fn context_formatted(self, detail: fmt::Arguments<'_>) -> Self {
        let context = |category: fn(String) -> Self, message: String, detail| {
            category(diagnostic_text(format_args!("{detail}: {message}")).unwrap_or(message))
        };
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
    // formal: open — Classify only unavailability and startup hold as runtime loss.
    pub fn is_runtime_loss(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::RuntimeStartupHold(_))
    }

    #[doc(hidden)]
    // formal: blocked — Keep the rejected category when the diagnostic cannot be admitted. | Rust formatting and scoped diagnostic formatter | Preserve the original operation text or the empty rejection on refusal. | boundary::errors::scoped_adapter_error_preserves_the_existing_failure_on_format_refusal
    pub fn unexpected_reply(operation: &str) -> Self {
        Self::Rejected(
            diagnostic_text(format_args!(
                "runtime returned a reply for a different operation while handling {operation}"
            ))
            .unwrap_or_default(),
        )
    }
}

impl From<WireValueError> for AdapterError {
    // formal: open — Preserve the exact rejection or unavailability category and detail.
    fn from(error: WireValueError) -> Self {
        match error {
            WireValueError::Rejected(detail) => Self::Rejected(detail),
            WireValueError::Unavailable(detail) => Self::Unavailable(detail),
        }
    }
}

impl From<crate::sandbox_metrics::MetricsExportError> for AdapterError {
    // formal: blocked — Preserve the adapter error variant and message for each contract refusal. | error mapping | The public adapter error holds opaque owned strings and the conversion must preserve both variants. | sandbox_contract_compatibility::metrics_errors_keep_the_adapter_variants_and_messages
    fn from(error: crate::sandbox_metrics::MetricsExportError) -> Self {
        match error {
            crate::sandbox_metrics::MetricsExportError::InvalidSelection => Self::Rejected(error.to_string()),
            crate::sandbox_metrics::MetricsExportError::InvalidResponse => Self::Unavailable(error.to_string()),
        }
    }
}
