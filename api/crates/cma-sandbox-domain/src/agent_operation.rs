use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::SandboxModelError;
use crate::agent_operation_delivery::{
    OperationDeliveryAction, OperationDeliveryEvidence, RetiredPromptEvidence,
    permits_operation_delivery, valid_operation_delivery, valid_retired_prompt_recovery,
};
use crate::agent_setting_record::AgentSettings;

pub mod admission;
pub mod failure;
pub mod service_origin;

pub use cma_conversation_types::sandbox::{AgentApprovalDecision, AgentOperationKind};

pub use crate::agent_operation_delivery::AgentOperationDelivery;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentOperationIntent {
    RefreshContext {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        service_origin: Option<String>,
        revision: u64,
        readiness_receipt: String,
        guidance: String,
        previous_guidance: Vec<String>,
        settings: AgentSettings,
        working_directory: Option<String>,
    },
    UpdateSettings {
        settings: AgentSettings,
        previous: Option<AgentSettings>,
    },
    SendMessage {
        payload_sha256: String,
    },
    Steer {
        payload_sha256: String,
    },
    Interrupt,
    AnswerApproval {
        approval_id: String,
        decision: AgentApprovalDecision,
    },
}

impl AgentOperationIntent {
    // formal: open — State the input digest and SendMessage field projection at the SHA-2 boundary.
    pub fn send_message(content: &str) -> Self {
        Self::SendMessage {
            payload_sha256: hex_sha256(content.as_bytes()),
        }
    }

    // formal: open — State the input digest and Steer field projection at the SHA-2 boundary.
    pub fn steer(content: &str) -> Self {
        Self::Steer {
            payload_sha256: hex_sha256(content.as_bytes()),
        }
    }

    // formal: core — Preserve the approved identifier and chosen decision in the retained variant. | agent_operation::admission::admit_operation_approval
    pub fn answer_approval(
        approval_id: String,
        decision: AgentApprovalDecision,
    ) -> Result<Self, SandboxModelError> {
        let (approval_id, decision) = admission::admit_operation_approval(approval_id, decision)?;
        Ok(Self::AnswerApproval {
            approval_id,
            decision,
        })
    }

    // formal: open — Prove every payload variant maps to its operation kind.
    pub const fn kind(&self) -> AgentOperationKind {
        match self {
            Self::RefreshContext { .. } => AgentOperationKind::RefreshContext,
            Self::UpdateSettings { .. } => AgentOperationKind::UpdateSettings,
            Self::SendMessage { .. } => AgentOperationKind::SendMessage,
            Self::Steer { .. } => AgentOperationKind::Steer,
            Self::Interrupt => AgentOperationKind::Interrupt,
            Self::AnswerApproval { .. } => AgentOperationKind::AnswerApproval,
        }
    }

    // formal: open — Prove the remaining validation choices and precedence for this operation record or intent.
    fn validate(&self) -> Result<(), SandboxModelError> {
        let valid = match self {
            Self::RefreshContext {
                service_origin,
                revision,
                readiness_receipt,
                guidance,
                previous_guidance,
                settings,
                working_directory,
            } => {
                *revision > 0
                    && service_origin
                        .as_ref()
                        .is_none_or(|origin| valid_service_origin(origin))
                    && valid_sha256(readiness_receipt)
                    && !guidance.is_empty()
                    && guidance.len() <= 16 * 1024
                    && !guidance.contains('\0')
                    && previous_guidance.len() <= 8
                    && previous_guidance
                        .iter()
                        .all(|p| !p.is_empty() && p.len() <= 16 * 1024 && !p.contains('\0'))
                    && settings.validate().is_ok()
                    && working_directory.as_ref().is_none_or(|cwd| {
                        cwd.starts_with('/') && cwd.len() <= 4096 && !cwd.contains('\0')
                    })
            }
            Self::UpdateSettings { settings, previous } => {
                settings.validate().is_ok()
                    && previous
                        .as_ref()
                        .is_none_or(|value| value.validate().is_ok())
            }
            Self::SendMessage { payload_sha256 } | Self::Steer { payload_sha256 } => {
                valid_sha256(payload_sha256)
            }
            Self::Interrupt => true,
            Self::AnswerApproval { approval_id, .. } => {
                admission::valid_operation_approval_id(approval_id)
            }
        };
        valid
            .then_some(())
            .ok_or_else(|| SandboxModelError::invalid_value("agent.operation.intent"))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOperationFailure {
    pub code: String,
    pub detail: String,
    pub occurred_at: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentOperationFailure", rename = "AgentOperationFailure", deny_unknown_fields)]
struct AgentOperationFailureWire {
    code: String,
    detail: String,
    occurred_at: String,
}

impl Serialize for AgentOperationFailure {
    // formal: no decision — Write the original retained failure fields.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentOperationFailureWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentOperationFailure {
    // formal: no decision — Read the original retained failure fields.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentOperationFailureWire::deserialize(deserializer)
    }
}

impl AgentOperationFailure {
    // formal: core — Pass the converted values unchanged to the checked constructor. | agent_operation::failure::build_operation_failure
    pub fn new(
        code: impl Into<String>,
        detail: impl Into<String>,
        occurred_at: impl Into<String>,
    ) -> Result<Self, SandboxModelError> {
        failure::build_operation_failure(code.into(), detail.into(), occurred_at.into())
    }

    // formal: core — Check the actual retained failure. | agent_operation::failure::validate_operation_failure
    fn validate(&self) -> Result<(), SandboxModelError> {
        failure::validate_operation_failure(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentOperationRecord {
    pub sequence: u64,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    pub intent: AgentOperationIntent,
    pub state: AgentOperationDelivery,
    pub dispatch_fenced_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_confirmed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<AgentOperationFailure>,
}

impl AgentOperationRecord {
    // formal: open — Prove the initialized fields and exact validation result.
    pub fn new(
        sequence: u64,
        runtime_generation: u64,
        turn_sequence: u64,
        intent: AgentOperationIntent,
        dispatch_fenced_at: String,
    ) -> Result<Self, SandboxModelError> {
        let record = Self {
            sequence,
            runtime_generation,
            turn_sequence,
            intent,
            state: AgentOperationDelivery::DispatchFenced,
            dispatch_fenced_at,
            write_confirmed_at: None,
            execution_observed_at: None,
            failed_at: None,
            failure: None,
        };
        record.validate()?;
        Ok(record)
    }

    // formal: open — Prove the remaining validation choices and precedence for this operation record or intent.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        self.intent.validate()?;
        if self.sequence == 0
            || self.runtime_generation == 0
            || self.turn_sequence == 0
            || seconds_from_rfc3339(&self.dispatch_fenced_at).is_none()
            || self
                .write_confirmed_at
                .as_deref()
                .is_some_and(|value| seconds_from_rfc3339(value).is_none())
            || self
                .execution_observed_at
                .as_deref()
                .is_some_and(|value| seconds_from_rfc3339(value).is_none())
            || self
                .failed_at
                .as_deref()
                .is_some_and(|value| seconds_from_rfc3339(value).is_none())
            || self
                .failure
                .as_ref()
                .is_some_and(|failure| failure.validate().is_err())
        {
            return Err(SandboxModelError::invalid_value("agent.operation"));
        }
        valid_operation_delivery(
            self.state,
            OperationDeliveryEvidence {
                write: self.write_confirmed_at.is_some(),
                execution: self.execution_observed_at.is_some(),
                failed_at: self.failed_at.is_some(),
                failure: self.failure.is_some(),
            },
        )
        .then_some(())
        .ok_or_else(|| SandboxModelError::invalid_value("agent.operation.state"))
    }

    // formal: open — permits_operation_delivery proves admission; prove the exact update and validation order.
    pub fn mark_write_confirmed(&mut self, at: String) -> Result<(), SandboxModelError> {
        if !permits_operation_delivery(self.state, OperationDeliveryAction::ConfirmWrite) {
            return Err(SandboxModelError::invalid_value("agent.operation.write"));
        }
        self.clear_failure();
        self.state = AgentOperationDelivery::WriteConfirmed;
        self.write_confirmed_at = Some(at);
        self.validate()
    }

    // formal: open — permits_operation_delivery proves admission; prove the exact update and validation order.
    pub fn mark_execution_observed(&mut self, at: String) -> Result<(), SandboxModelError> {
        if !permits_operation_delivery(self.state, OperationDeliveryAction::ObserveExecution) {
            return Err(SandboxModelError::invalid_value(
                "agent.operation.execution",
            ));
        }
        self.clear_failure();
        self.state = AgentOperationDelivery::ExecutionObserved;
        self.execution_observed_at = Some(at);
        self.validate()
    }

    // formal: open — Prove failure-field publication and its mutation timing.
    pub fn mark_pre_write_failed(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        self.require_fenced()?;
        self.state = AgentOperationDelivery::PreWriteFailed;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    // formal: open — Prove recovery-field publication and its mutation timing.
    pub fn require_recovery(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        self.require_fenced()?;
        self.state = AgentOperationDelivery::RecoveryRequired;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    /// Explicit recovery for the legacy retired-link classification bug.
    /// Both emitters of this exact SendMessage error returned before writing
    /// the prompt frame. Never infer non-delivery from silence or other errors.
    /// The operator must still fence the original Agent/turn and preserve its
    /// message, history and runtime; this method does not retry any input.
    // formal: open — valid_retired_prompt_recovery proves eligibility; prove the exact recovered record and validation order.
    pub fn recover_retired_prompt_before_write(
        &mut self,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !valid_retired_prompt_recovery(RetiredPromptEvidence {
            state: self.state,
            is_send_message: matches!(self.intent, AgentOperationIntent::SendMessage { .. }),
            write_confirmed: self.write_confirmed_at.is_some(),
            execution_observed: self.execution_observed_at.is_some(),
            failure: self
                .failure
                .as_ref()
                .map(|failure| (failure.code.as_str(), failure.detail.as_str())),
            recovered_at: seconds_from_rfc3339(&at),
            failed_at: self.failed_at.as_deref().and_then(seconds_from_rfc3339),
        }) {
            return Err(SandboxModelError::invalid_value(
                "agent.operation.pre_write_recovery",
            ));
        }
        self.state = AgentOperationDelivery::PreWriteFailed;
        self.failed_at = Some(at.clone());
        self.failure = Some(AgentOperationFailure::new(
            "input_not_written",
            "the retired conversation link refused this prompt before writing it",
            at,
        )?);
        self.validate()
    }

    // formal: core — Delegates the current state and HoldDispatch action to permits_operation_delivery.
    pub const fn blocks_dispatch(&self) -> bool {
        permits_operation_delivery(self.state, OperationDeliveryAction::HoldDispatch)
    }

    /// Retire an unresolved write when its runtime is gone, preserving uncertainty.
    // formal: open — Prove loss publication following the dispatch-blocking guard.
    pub fn retire_lost_runtime(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        if !self.blocks_dispatch() {
            return Err(SandboxModelError::invalid_value("agent.operation.state"));
        }
        self.state = AgentOperationDelivery::RuntimeLost;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    // formal: core — permits_operation_delivery determines whether a dispatch can fail or require recovery.
    fn require_fenced(&self) -> Result<(), SandboxModelError> {
        permits_operation_delivery(self.state, OperationDeliveryAction::FailOrRequireRecovery)
            .then_some(())
            .ok_or_else(|| SandboxModelError::invalid_value("agent.operation.state"))
    }

    // formal: no decision — Clear both failure fields without reading the record.
    fn clear_failure(&mut self) {
        self.failed_at = None;
        self.failure = None;
    }
}

// formal: core — Check the retained digest with the shared lowercase hexadecimal rule. | agent_operation::admission::valid_operation_digest
fn valid_sha256(value: &str) -> bool {
    admission::valid_operation_digest(value)
}

// formal: no decision — Render the sha2::Sha256 library digest in lowercase hexadecimal.
fn hex_sha256(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

// formal: core — Forward the original spelling and URL parser fields to the checked origin rule. | agent_operation::service_origin::valid_operation_service_origin
fn valid_service_origin(origin: &str) -> bool {
    url::Url::parse(origin).is_ok_and(|url| {
        service_origin::valid_operation_service_origin(
            origin,
            service_origin::ServiceOriginParts {
                scheme: url.scheme(),
                host: url.host_str(),
                username: url.username(),
                password: url.password(),
                path: url.path(),
                query: url.query(),
                fragment: url.fragment(),
            },
        )
    })
}
