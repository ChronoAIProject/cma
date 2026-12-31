use cma_conversation_types::ConversationValueError;

use crate::budget_error::BudgetError;
use crate::capabilities::RuntimeCapability;
use crate::first_message_shape::FirstMessageDelivery;
use crate::status::AgentStatus;
use crate::SandboxCredentialPrerequisiteError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_operation_error_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AgentOperationError {
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Budget(BudgetError),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new work is temporarily paused; existing work continues")
    )]
    AdmissionPaused,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("guaranteed model funding is unsupported")
    )]
    ModelFundingUnsupported,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    ModelFunding(FundingError),
    #[cfg_attr(not(verus_keep_ghost), error("active session capacity is unavailable"))]
    SessionCapacityUnavailable,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Connection(#[cfg_attr(not(verus_keep_ghost), from)] SandboxCredentialPrerequisiteError),
    #[cfg_attr(not(verus_keep_ghost), error("forbidden"))]
    Forbidden,
    #[cfg_attr(not(verus_keep_ghost), error("agent not found"))]
    NotFound,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent status does not permit this operation: {status:?}")
    )]
    StatusConflict { status: AgentStatus },
    #[cfg_attr(not(verus_keep_ghost), error("agent has no active turn"))]
    NoActiveTurn,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent approval is not pending: {approval_id}")
    )]
    ApprovalNotPending { approval_id: String },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent first message still owns input delivery: {state:?}")
    )]
    FirstMessageReserved { state: FirstMessageDelivery },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent operation is still dispatching: {operation_sequence}")
    )]
    DispatchInProgress { operation_sequence: u64 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent operation requires explicit recovery: {operation_sequence}")
    )]
    DispatchRecoveryRequired { operation_sequence: u64 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent runtime does not support {capability:?}")
    )]
    CapabilityUnsupported { capability: RuntimeCapability },
    #[cfg_attr(not(verus_keep_ghost), error("agent input content is not supported"))]
    ContentUnsupported,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent queued-message capacity reached: {limit}")
    )]
    QueueCapacityExceeded { limit: usize },
    #[cfg_attr(not(verus_keep_ghost), error("agent lifecycle authority is stale"))]
    StaleWorkAuthority,
    #[cfg_attr(not(verus_keep_ghost), error("agent request is invalid: {0}"))]
    InvalidRequest(String),
    #[cfg_attr(not(verus_keep_ghost), error(
        "skill {id:?} is installed at version {installed:?}; changing it to version {requested:?} is unsupported"
    ))]
    SkillVersionUpgradeUnsupported {
        id: String,
        installed: String,
        requested: String,
    },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new skill upgrade admission is disabled")
    )]
    SkillUpgradeDisabled,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("skill installation history capacity reached")
    )]
    SkillHistoryFull,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent changed while the operation was being fenced")
    )]
    Conflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("configuration admission lost a concurrent state comparison")
    )]
    ConfigurationAdmissionConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent preferences revision does not match")
    )]
    PreferencesRevisionMismatch,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("sandbox checkpoint is in progress; input was not admitted")
    )]
    CheckpointInProgress,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the previous turn does not match the conversation's latest turn")
    )]
    PreviousTurnConflict,
    #[cfg_attr(not(verus_keep_ghost), error("agent log capacity exceeded"))]
    LogCapacityExceeded,
    #[cfg_attr(not(verus_keep_ghost), error("agent data is not usable: {0}"))]
    Corrupt(String),
    #[cfg_attr(not(verus_keep_ghost), error("agent runtime is unavailable: {0}"))]
    RuntimeUnavailable(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent runtime attachment is unavailable: {0}")
    )]
    RuntimeAttachmentUnavailable(AgentRuntimeError),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent operation delivery is ambiguous at fence {operation_sequence}: {detail}")
    )]
    DeliveryAmbiguous {
        operation_sequence: u64,
        detail: String,
    },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent operation outcome could not be made durable: {0}")
    )]
    OutcomeUnavailable(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent operation store is unavailable: {0}")
    )]
    Unavailable(String),
}

impl AgentOperationError {
    // Rule — Return the original public code for every Agent operation refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_operation_code_rule(self, result)))]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Budget(reason) => reason.code(),
            Self::AdmissionPaused => "admission_paused",
            Self::ModelFundingUnsupported => "model_funding_unsupported",
            Self::ModelFunding(_) => "model_funding_refused",
            Self::SessionCapacityUnavailable => "session_capacity_unavailable",
            Self::Connection(error) => error.code(),
            Self::Forbidden => "forbidden",
            Self::NotFound => "agent_not_found",
            Self::StatusConflict { .. } => "agent_status_conflict",
            Self::NoActiveTurn => "agent_turn_not_active",
            Self::ApprovalNotPending { .. } => "agent_approval_not_pending",
            Self::FirstMessageReserved { .. } => "agent_first_message_reserved",
            Self::DispatchInProgress { .. } => "agent_dispatch_in_progress",
            Self::DispatchRecoveryRequired { .. } => "agent_dispatch_recovery_required",
            Self::CapabilityUnsupported { .. } => "agent_capability_unsupported",
            Self::ContentUnsupported => "agent_content_unsupported",
            Self::QueueCapacityExceeded { .. } => "agent_message_queue_full",
            Self::StaleWorkAuthority => "agent_work_authority_stale",
            Self::InvalidRequest(_) => "invalid_agent_operation",
            Self::SkillVersionUpgradeUnsupported { .. } => {
                "agent_skill_version_upgrade_unsupported"
            }
            Self::SkillUpgradeDisabled => "agent_skill_upgrade_disabled",
            Self::SkillHistoryFull => "agent_skill_history_full",
            Self::Conflict
            | Self::ConfigurationAdmissionConflict
            | Self::PreferencesRevisionMismatch => "agent_operation_conflict",
            Self::CheckpointInProgress => "sandbox_checkpoint_in_progress",
            Self::PreviousTurnConflict => "agent_previous_turn_conflict",
            Self::LogCapacityExceeded => "agent_log_capacity_exceeded",
            Self::Corrupt(_) => "stored_agent_corrupt",
            Self::RuntimeUnavailable(_) | Self::RuntimeAttachmentUnavailable(_) => {
                "agent_runtime_unavailable"
            }
            Self::DeliveryAmbiguous { .. } => "agent_delivery_ambiguous",
            Self::OutcomeUnavailable(_) => "agent_operation_outcome_unavailable",
            Self::Unavailable(_) => "agent_operation_unavailable",
        }
    }
}

impl From<FundingError> for AgentOperationError {
    // formal: core — Use the original classification of the funding refusal. | agent_operation_error::funding_operation_error
    fn from(error: FundingError) -> Self {
        funding_operation_error(error)
    }
}

// Rule — Preserve the funding refusal, with the dedicated error for unsupported funding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_operation_error_rule(error, result)))]
pub fn funding_operation_error(error: FundingError) -> AgentOperationError {
    if matches!(error, FundingError::Unsupported) {
        AgentOperationError::ModelFundingUnsupported
    } else {
        AgentOperationError::ModelFunding(error)
    }
}

impl From<ConversationValueError> for AgentOperationError {
    // formal: no decision — Carry the detail of the sole ConversationValueError variant.
    fn from(error: ConversationValueError) -> Self {
        match error {
            ConversationValueError::InvalidRequest(detail) => Self::InvalidRequest(detail),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AgentRuntimeError {
    #[cfg_attr(not(verus_keep_ghost), error("agent runtime connection not found"))]
    NotFound,
    #[cfg_attr(not(verus_keep_ghost), error("agent runtime generation is stale"))]
    StaleGeneration,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent runtime registry is unavailable: {0}")
    )]
    Unavailable(String),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum FundingError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("guaranteed model funding is unsupported")
    )]
    Unsupported,
    #[cfg_attr(not(verus_keep_ghost), error("model funding is insufficient"))]
    Insufficient,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("model funding is temporarily unavailable")
    )]
    Unavailable,
    #[cfg_attr(not(verus_keep_ghost), error("model funding can no longer begin"))]
    Expired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("model funding no longer matches the selected credential")
    )]
    BindingChanged,
    #[cfg_attr(not(verus_keep_ghost), error("no model funding reservation exists"))]
    NoReservation,
    #[cfg_attr(not(verus_keep_ghost), error("model funding checkpoint changed"))]
    CheckpointChanged,
    #[cfg_attr(not(verus_keep_ghost), error("model work requires reconciliation"))]
    ReconciliationRequired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("model funding continuation is forbidden")
    )]
    Forbidden,
}
