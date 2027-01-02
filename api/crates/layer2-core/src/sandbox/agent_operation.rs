use cma_operation_runner::fenced_timeout::agent_validation_rules::{
    agent_operation_failure_step, agent_operation_intent_step, agent_operation_record_step,
    agent_service_origin_valid, Delivery, FailureCheck, FailureStep, IntentCheck, IntentStep,
    RecordCheck, RecordStep, ServiceOrigin,
};
use cma_operation_runner::fenced_timeout::turn_delivery_rules::{
    turn_delivery_transition, TurnDeliveryRefusal, TurnDeliveryState, TurnDeliveryWrite,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::seconds_from_rfc3339;

use super::store::open_send_rules::{send_end, RuntimeProof, SendEnd};
use super::SandboxModelError;

pub use super::store::open_send_rules::AgentOperationDelivery;
impl AgentOperationDelivery {
    pub(super) const fn turn_delivery_state(self) -> TurnDeliveryState {
        match self {
            Self::DispatchFenced => TurnDeliveryState::Fenced,
            Self::WriteConfirmed => TurnDeliveryState::Confirmed,
            Self::ExecutionObserved => TurnDeliveryState::Observed,
            Self::PreWriteFailed => TurnDeliveryState::PreWriteFailed,
            Self::RecoveryRequired => TurnDeliveryState::RecoveryRequired,
            Self::RuntimeLost => TurnDeliveryState::RuntimeLost,
        }
    }
}

pub(super) fn delivery_transition_error(refusal: TurnDeliveryRefusal) -> SandboxModelError {
    let field = match refusal {
        TurnDeliveryRefusal::Write => "agent.operation.write",
        TurnDeliveryRefusal::Execution => "agent.operation.execution",
        TurnDeliveryRefusal::State => "agent.operation.state",
    };
    SandboxModelError::invalid_value(field)
}

pub use cma_conversation_types::sandbox::{AgentApprovalDecision, AgentOperationKind};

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
        settings: super::AgentSettings,
        working_directory: Option<String>,
    },
    UpdateSettings {
        settings: super::AgentSettings,
        previous: Option<super::AgentSettings>,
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
    pub fn send_message(content: &str) -> Self {
        Self::SendMessage {
            payload_sha256: hex_sha256(content.as_bytes()),
        }
    }

    pub fn steer(content: &str) -> Self {
        Self::Steer {
            payload_sha256: hex_sha256(content.as_bytes()),
        }
    }

    pub fn answer_approval(
        approval_id: String,
        decision: AgentApprovalDecision,
    ) -> Result<Self, SandboxModelError> {
        let intent = Self::AnswerApproval {
            approval_id,
            decision,
        };
        intent.validate()?;
        Ok(intent)
    }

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

    // formal: open — Apply the ordered intent rule to the retained payload and perform its requested URL and settings reads. | cma_operation_runner::fenced_timeout::agent_validation_rules::agent_operation_intent_step
    fn validate(&self) -> Result<(), SandboxModelError> {
        let invalid = || SandboxModelError::invalid_value("agent.operation.intent");
        let step = match self {
            Self::RefreshContext {
                service_origin,
                revision,
                readiness_receipt,
                guidance,
                previous_guidance,
                settings,
                working_directory,
            } => {
                let step = agent_operation_intent_step(IntentCheck::Refresh {
                    revision: *revision,
                    origin: service_origin.as_deref(),
                });
                let step = match step {
                    IntentStep::ReadOrigin(origin) => agent_operation_intent_step(
                        IntentCheck::RefreshOrigin(valid_service_origin(origin)),
                    ),
                    step => step,
                };
                if step != IntentStep::CheckRefreshContent {
                    return Err(invalid());
                }
                if agent_operation_intent_step(IntentCheck::RefreshContent {
                    receipt: readiness_receipt,
                    guidance,
                    prior: previous_guidance,
                }) != IntentStep::ValidateRefreshSettings
                {
                    return Err(invalid());
                }
                agent_operation_intent_step(IntentCheck::RefreshSettings {
                    valid: settings.validate().is_ok(),
                    directory: working_directory.as_deref(),
                })
            }
            Self::UpdateSettings { settings, previous } => {
                let step = agent_operation_intent_step(IntentCheck::UpdateSettings {
                    valid: settings.validate().is_ok(),
                    has_previous: previous.is_some(),
                });
                match (step, previous) {
                    (IntentStep::ValidatePreviousSettings, Some(previous)) => {
                        agent_operation_intent_step(IntentCheck::PreviousSettings(
                            previous.validate().is_ok(),
                        ))
                    }
                    (step, _) => step,
                }
            }
            Self::SendMessage { payload_sha256 } | Self::Steer { payload_sha256 } => {
                agent_operation_intent_step(IntentCheck::Payload(payload_sha256))
            }
            Self::Interrupt => agent_operation_intent_step(IntentCheck::Interrupt),
            Self::AnswerApproval { approval_id, .. } => {
                agent_operation_intent_step(IntentCheck::Approval(approval_id))
            }
        };
        if step != IntentStep::Accept {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentOperationFailure {
    pub code: String,
    pub detail: String,
    pub occurred_at: String,
}

impl AgentOperationFailure {
    pub fn new(
        code: impl Into<String>,
        detail: impl Into<String>,
        occurred_at: impl Into<String>,
    ) -> Result<Self, SandboxModelError> {
        let failure = Self {
            code: code.into(),
            detail: detail.into(),
            occurred_at: occurred_at.into(),
        };
        failure.validate()?;
        Ok(failure)
    }

    // formal: open — Pass the original failure texts and parse the timestamp only when the rule requests it. | cma_operation_runner::fenced_timeout::agent_validation_rules::agent_operation_failure_step
    fn validate(&self) -> Result<(), SandboxModelError> {
        if agent_operation_failure_step(FailureCheck::Text {
            code: &self.code,
            detail: &self.detail,
        }) != FailureStep::ReadTime
            || agent_operation_failure_step(FailureCheck::Time(seconds_from_rfc3339(
                &self.occurred_at,
            ))) != FailureStep::Accept
        {
            return Err(SandboxModelError::invalid_value("agent.operation.failure"));
        }
        Ok(())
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

    // formal: open — Forward the exact intent error, then apply the operation rule to the original coordinates, timestamps, nested failure and delivery state. | cma_operation_runner::fenced_timeout::agent_validation_rules::agent_operation_record_step
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        self.intent.validate()?;
        if agent_operation_record_step(RecordCheck::Coordinates {
            sequence: self.sequence,
            generation: self.runtime_generation,
            turn: self.turn_sequence,
        }) != RecordStep::ReadDispatch
            || agent_operation_record_step(RecordCheck::Dispatch(seconds_from_rfc3339(
                &self.dispatch_fenced_at,
            ))) != RecordStep::ReadWrite
            || agent_operation_record_step(RecordCheck::Write(
                self.write_confirmed_at.as_deref().map(seconds_from_rfc3339),
            )) != RecordStep::ReadExecution
            || agent_operation_record_step(RecordCheck::Execution(
                self.execution_observed_at
                    .as_deref()
                    .map(seconds_from_rfc3339),
            )) != RecordStep::ReadFailed
            || agent_operation_record_step(RecordCheck::Failed(
                self.failed_at.as_deref().map(seconds_from_rfc3339),
            )) != RecordStep::ValidateFailure
            || agent_operation_record_step(RecordCheck::Failure(
                self.failure
                    .as_ref()
                    .map(|failure| failure.validate().is_ok()),
            )) != RecordStep::CheckDelivery
        {
            return Err(SandboxModelError::invalid_value("agent.operation"));
        }
        let state = match self.state {
            AgentOperationDelivery::DispatchFenced => Delivery::DispatchFenced,
            AgentOperationDelivery::WriteConfirmed => Delivery::WriteConfirmed,
            AgentOperationDelivery::ExecutionObserved => Delivery::ExecutionObserved,
            AgentOperationDelivery::PreWriteFailed => Delivery::PreWriteFailed,
            AgentOperationDelivery::RecoveryRequired => Delivery::RecoveryRequired,
            AgentOperationDelivery::RuntimeLost => Delivery::RuntimeLost,
        };
        if agent_operation_record_step(RecordCheck::Delivery {
            state,
            written: self.write_confirmed_at.is_some(),
            observed: self.execution_observed_at.is_some(),
            failed: self.failed_at.is_some(),
            failure: self.failure.is_some(),
        }) != RecordStep::Accept
        {
            return Err(SandboxModelError::invalid_value("agent.operation.state"));
        }
        Ok(())
    }

    pub fn mark_write_confirmed(&mut self, at: String) -> Result<(), SandboxModelError> {
        turn_delivery_transition(
            self.state.turn_delivery_state(),
            TurnDeliveryWrite::ConfirmWrite,
        )
        .map_err(delivery_transition_error)?;
        self.clear_failure();
        self.state = AgentOperationDelivery::WriteConfirmed;
        self.write_confirmed_at = Some(at);
        self.validate()
    }

    pub fn mark_execution_observed(&mut self, at: String) -> Result<(), SandboxModelError> {
        turn_delivery_transition(
            self.state.turn_delivery_state(),
            TurnDeliveryWrite::ObserveExecution,
        )
        .map_err(delivery_transition_error)?;
        self.clear_failure();
        self.state = AgentOperationDelivery::ExecutionObserved;
        self.execution_observed_at = Some(at);
        self.validate()
    }

    pub fn mark_pre_write_failed(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        turn_delivery_transition(
            self.state.turn_delivery_state(),
            TurnDeliveryWrite::FailBeforeWrite,
        )
        .map_err(delivery_transition_error)?;
        self.state = AgentOperationDelivery::PreWriteFailed;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    /// Close a send that its original runtime proved it never admitted. Only a
    /// settlement that holds this proof may call it. An elapsed time or a
    /// missing answer is no proof.
    // formal: core — Record the end that the proved rule gives this send. | sandbox::store::open_send_rules::send_end
    pub(crate) fn mark_never_received(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        if send_end(self.state.send_state(), RuntimeProof::NeverReceived) != SendEnd::NotReceived {
            return Err(SandboxModelError::invalid_value("agent.operation.state"));
        }
        self.state = AgentOperationDelivery::PreWriteFailed;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    pub fn require_recovery(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        turn_delivery_transition(
            self.state.turn_delivery_state(),
            TurnDeliveryWrite::RequireRecovery,
        )
        .map_err(delivery_transition_error)?;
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
    pub fn recover_retired_prompt_before_write(
        &mut self,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.state != AgentOperationDelivery::RecoveryRequired
            || !matches!(self.intent, AgentOperationIntent::SendMessage { .. })
            || self.write_confirmed_at.is_some()
            || self.execution_observed_at.is_some()
            || self.failure.as_ref().is_none_or(|failure| {
                failure.code != "input_write_ambiguous"
                    || failure.detail != "runtime unavailable: conversation link has retired"
            })
            || seconds_from_rfc3339(&at).is_none()
            || self
                .failed_at
                .as_ref()
                .is_none_or(|failed| seconds_from_rfc3339(&at) < seconds_from_rfc3339(failed))
        {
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

    pub const fn blocks_dispatch(&self) -> bool {
        matches!(
            self.state,
            AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::RecoveryRequired
        )
    }

    /// Retire an unresolved write when its runtime is gone, preserving uncertainty.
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

    fn clear_failure(&mut self) {
        self.failed_at = None;
        self.failure = None;
    }
}

fn hex_sha256(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

// formal: open — Pass the original string and every parsed URL component to the service-origin rule. | cma_operation_runner::fenced_timeout::agent_validation_rules::agent_service_origin_valid
fn valid_service_origin(origin: &str) -> bool {
    let parsed = url::Url::parse(origin).ok();
    agent_service_origin_valid(
        origin,
        parsed.as_ref().map(|url| ServiceOrigin {
            scheme: url.scheme(),
            host: url.host_str(),
            username: url.username(),
            password: url.password(),
            path: url.path(),
            query: url.query(),
            fragment: url.fragment(),
        }),
    )
}

#[cfg(test)]
#[path = "agent_validation_tests.rs"]
mod validation_tests;
