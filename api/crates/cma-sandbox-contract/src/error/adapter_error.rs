use std::fmt;

use crate::ingress_budget::diagnostic;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("adapter_error_spec.rs");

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

/// A provider-neutral adapter failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AdapterError {
    /// A prompt was refused before its frame reached the transport writer.
    #[cfg_attr(not(verus_keep_ghost), error("runtime prompt was not written: {0}"))]
    PromptNotWritten(String),
    #[cfg_attr(not(verus_keep_ghost), error("input authority temporarily unavailable: {0}"))]
    InputAuthorityUnavailable(String),
    #[cfg_attr(not(verus_keep_ghost), error("runtime unavailable: {0}"))]
    Unavailable(String),
    #[cfg_attr(not(verus_keep_ghost), error("the desktop is starting"))]
    DesktopStarting,
    #[cfg_attr(not(verus_keep_ghost), error("the desktop has stopped recovering"))]
    DesktopFailed,
    /// A create readiness observation; it does not prove runtime loss or permit replacement.
    #[cfg_attr(not(verus_keep_ghost), error("native claim is not ready: {0}"))]
    NativeClaimNotReady(NativeClaimGuardReason),
    #[cfg_attr(not(verus_keep_ghost), error("runtime rejected request: {0}"))]
    Rejected(String),
    #[cfg_attr(not(verus_keep_ghost), error("runtime discarded Workspace initialization: {}", .0.reason))]
    InitializeWorkspaceDiscarded(InitializeWorkspaceFailureEvidence),
    /// The admitted identity is intact, but the provider's current spec differs.
    #[cfg_attr(not(verus_keep_ghost), error("Sandbox spec differs from its admitted configuration"))]
    AdmittedSandboxSpecDrift,
    #[cfg_attr(not(verus_keep_ghost), error("native pool or template differs from its recorded configuration"))]
    NativePoolConfigurationDrift,
    #[cfg_attr(not(verus_keep_ghost), error("native pool binding UID changed"))]
    NativePoolBindingUidMismatch,
    #[cfg_attr(not(verus_keep_ghost), error("native pool target changed outside its watermark"))]
    NativePoolTargetWatermarkDrift,
    #[cfg_attr(not(verus_keep_ghost), error("native pool target generation was superseded"))]
    NativePoolTargetSuperseded,
    #[cfg_attr(not(verus_keep_ghost), error("native spare drain found an unrecorded or ambiguous Claim"))]
    NativePoolDrainUnrecordedClaim,
    #[cfg_attr(not(verus_keep_ghost), error("native spare drain found a retained or unproven Sandbox attached to the pool"))]
    NativePoolDrainAttachedMember,
    #[cfg_attr(not(verus_keep_ghost), error("recorded native definitions absent (pool={pool}, template={template})"))]
    NativePoolDefinitionAbsent { pool: bool, template: bool },
    /// Current authority no longer permits the operation.
    #[cfg_attr(not(verus_keep_ghost), error("current access authority was revoked"))]
    AccessRevoked,
    /// Returned before receipt lookup when the runtime has newer authority.
    #[cfg_attr(not(verus_keep_ghost), error("runtime authority fence is stale (current fence {current_fence})"))]
    StaleFence { current_fence: u64 },
    #[cfg_attr(not(verus_keep_ghost), error("skill upgrade refused: {0}"))]
    SkillUpgradeRefused(AgentSkillUpgradeRefusal),
    #[cfg_attr(not(verus_keep_ghost), error("runtime rejected conflicting operation identity: {0}"))]
    OperationIdentityConflict(String),
    /// Reachable runtime whose retained mutation ledger cannot admit work.
    #[cfg_attr(not(verus_keep_ghost), error("runtime ledger hold: {0}"))]
    RuntimeLedgerHold(String),
    /// Repeated acknowledged startup failures; original work remains pending.
    #[cfg_attr(not(verus_keep_ghost), error("runtime startup hold: {0}"))]
    RuntimeStartupHold(RuntimeStartupFailure),
    #[cfg_attr(not(verus_keep_ghost), error("no capacity for the requested runtime: {0}"))]
    AtCapacity(String),
    #[cfg_attr(not(verus_keep_ghost), error("transaction cleanup capacity is exhausted"))]
    TransactionCleanupCapacityExhausted,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    RuntimeCapacity(#[cfg_attr(not(verus_keep_ghost), from)] RuntimeCapacityFailure),
    #[cfg_attr(not(verus_keep_ghost), error("runtime capability is not supported: {0}"))]
    Unsupported(String),
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    RuntimeContractMismatch(#[cfg_attr(not(verus_keep_ghost), from)] RuntimeContractMismatch),
    /// Admitted target runtime container exited nonzero before becoming ready.
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    RuntimeTargetStartupExited(#[cfg_attr(not(verus_keep_ghost), from)] RuntimeTargetStartupExit),
}

/// The original category of an error that can carry contextual diagnostic text.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextCategory {
    PromptNotWritten,
    InputAuthorityUnavailable,
    Unavailable,
    Rejected,
    OperationIdentityConflict,
    RuntimeLedgerHold,
    AtCapacity,
    Unsupported,
}

/// Typed errors bypass formatting. Text-bearing errors retain their original detail.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ContextApplication {
    Unchanged(AdapterError),
    Format(ContextCategory, String),
}

impl ContextCategory {
    // Rule — Rebuild the original text category with exactly the supplied diagnostic.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adapter_context_message_rule(self, &message, &result)))]
    pub fn with_message(self, message: String) -> AdapterError {
        match self {
            Self::PromptNotWritten => AdapterError::PromptNotWritten(message),
            Self::InputAuthorityUnavailable => AdapterError::InputAuthorityUnavailable(message),
            Self::Unavailable => AdapterError::Unavailable(message),
            Self::Rejected => AdapterError::Rejected(message),
            Self::OperationIdentityConflict => AdapterError::OperationIdentityConflict(message),
            Self::RuntimeLedgerHold => AdapterError::RuntimeLedgerHold(message),
            Self::AtCapacity => AdapterError::AtCapacity(message),
            Self::Unsupported => AdapterError::Unsupported(message),
        }
    }
}

impl AdapterError {
    /// These Create refusals have a closed dispatch right and cannot progress by retrying it.
    pub const CREATE_DISPATCH_EXHAUSTED: &str =
        "Create provider request was not sent after three attempts";
    pub const CREATE_DISPATCH_REFUSED: &str = "provider refused the original Create POST";

    /// Decode the authenticated v4 fence refusal without conflating other conflicts.
    // formal: core — Read the authenticated refusal only for an HTTP conflict and carry its exact fence. | HTTP status and Serde JSON | Read the status before decoding the same body as MutationRefusal. | error::adapter_error::stale_fence_from_conflict
    pub fn from_v4_conflict(status: http::StatusCode, body: &[u8]) -> Option<Self> {
        stale_fence_from_conflict(status.as_u16(), || {
            let MutationRefusal::StaleFence { current_fence } = serde_json::from_slice(body).ok()?;
            Some(current_fence)
        })
    }

    #[doc(hidden)]
    // Rule — Only native pool configuration drift and missing native definitions hold binding.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pool_binding_hold_rule(self, result)))]
    pub fn is_native_pool_binding_hold(&self) -> bool {
        matches!(
            self,
            Self::NativePoolConfigurationDrift | Self::NativePoolDefinitionAbsent { .. }
        )
    }

    #[doc(hidden)]
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const NATIVE_HOME_IDENTITY_REFUSAL: &str =
        "native home identity changed or disappeared";

    #[must_use]
    // Rule — Identify an exact native Home identity refusal only in the rejected category.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_identity_refusal_rule(self, result)))]
    pub fn is_native_home_identity_refusal(&self) -> bool {
        matches!(self, Self::Rejected(detail) if detail.as_str() == Self::NATIVE_HOME_IDENTITY_REFUSAL)
    }

    /// Add diagnostic context without changing the failure category.
    #[must_use]
    // formal: no decision — Pass the original borrowed context to the formatting path.
    pub fn context(self, context: &str) -> Self {
        self.context_formatted(format_args!("{context}"))
    }

    #[doc(hidden)]
    // formal: core — Format exactly the eligible errors and preserve their original detail on refusal. | Tokio task-local formatting | Reapply the selected typed category to the accepted text or the original message. | error::adapter_error::AdapterError::context_application
    pub fn context_formatted(self, detail: fmt::Arguments<'_>) -> Self {
        match self.context_application() {
            ContextApplication::Unchanged(error) => error,
            ContextApplication::Format(category, message) => {
                let contextualized = diagnostic::format_detail(format_args!("{detail}: {message}"))
                    .unwrap_or(message);
                category.with_message(contextualized)
            }
        }
    }

    // Rule — Format only the original text categories and carry every other error intact.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adapter_error_context_rule(&self, &result)))]
    pub fn context_application(self) -> ContextApplication {
        match self {
            Self::PromptNotWritten(message) => ContextApplication::Format(ContextCategory::PromptNotWritten, message),
            Self::InputAuthorityUnavailable(message) => ContextApplication::Format(ContextCategory::InputAuthorityUnavailable, message),
            Self::Unavailable(message) => ContextApplication::Format(ContextCategory::Unavailable, message),
            Self::Rejected(message) => ContextApplication::Format(ContextCategory::Rejected, message),
            Self::OperationIdentityConflict(message) => ContextApplication::Format(ContextCategory::OperationIdentityConflict, message),
            Self::RuntimeLedgerHold(message) => ContextApplication::Format(ContextCategory::RuntimeLedgerHold, message),
            Self::AtCapacity(message) => ContextApplication::Format(ContextCategory::AtCapacity, message),
            Self::Unsupported(message) => ContextApplication::Format(ContextCategory::Unsupported, message),
            original => ContextApplication::Unchanged(original),
        }
    }

    /// The runtime is unreachable or held at startup. Physical finality requires
    /// independent evidence of exact provider absence.
    #[must_use]
    // Rule — Only current runtime unavailability and startup hold report runtime loss.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adapter_runtime_loss_rule(self, result)))]
    pub fn is_runtime_loss(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::RuntimeStartupHold(_))
    }

    #[doc(hidden)]
    // formal: blocked — Keep the rejected category when the diagnostic cannot be admitted. | Rust formatting and scoped diagnostic formatter | Preserve the original operation text or the empty rejection on refusal. | boundary::errors::scoped_adapter_error_preserves_the_existing_failure_on_format_refusal
    pub fn unexpected_reply(operation: &str) -> Self {
        diagnostic::make_preserving_category(
            Self::Rejected,
            format_args!(
                "runtime returned a reply for a different operation while handling {operation}"
            ),
        )
    }
}

// RFC 9110 section 15.5.10 defines the HTTP Conflict response as 409.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_CONFLICT: u16 = 409;

// Rule — Only an HTTP conflict can carry a decoded stale fence. Preserve the observed fence or the decode refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires status == HTTP_CONFLICT ==> read_fence.requires(()) && decoded_fence_unique(read_fence),
    ensures stale_fence_conflict_rule(status, read_fence, result),
))]
pub fn stale_fence_from_conflict(
    status: u16,
    read_fence: impl FnOnce() -> Option<u64>,
) -> Option<AdapterError> {
    if status != HTTP_CONFLICT {
        return None;
    }
    match read_fence() {
        Some(current_fence) => Some(AdapterError::StaleFence { current_fence }),
        None => None,
    }
}

impl From<WireValueError> for AdapterError {
    // formal: core — Carry the original Wire error through the exact category and text conversion. | error::adapter_error::from_wire_value
    fn from(error: WireValueError) -> Self {
        from_wire_value(error)
    }
}

// Rule — Preserve the exact Wire error category and the entire original diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wire_value_error_conversion_rule(&error, &result)))]
pub fn from_wire_value(error: WireValueError) -> AdapterError {
    match error {
        WireValueError::Rejected(detail) => AdapterError::Rejected(detail),
        WireValueError::Unavailable(detail) => AdapterError::Unavailable(detail),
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
