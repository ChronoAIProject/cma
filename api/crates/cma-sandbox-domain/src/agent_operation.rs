use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_operation_kind_spec.rs");

use crate::SandboxModelError;
use crate::agent_operation_delivery::{
    OperationDeliveryAction, RetiredPromptEvidence, permits_operation_delivery,
    valid_retired_prompt_recovery,
};
use crate::agent_setting_record::AgentSettings;
use crate::open_send_rules::{RuntimeProof, SendEnd, send_end};

pub mod admission;
pub mod confirmation;
pub mod failure;
pub mod intent_text;
pub mod intent_validation;
pub mod record_validation;
pub mod service_origin;
pub mod terminal_delivery;

pub use cma_conversation_types::sandbox::{AgentApprovalDecision, AgentOperationKind};

pub use crate::agent_operation_delivery::AgentOperationDelivery;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "type", rename_all = "snake_case", deny_unknown_fields))]
pub enum AgentOperationIntent {
    RefreshContext {
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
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

/// Caller-selected custody path for a computed operation payload digest.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationPayloadKind {
    SendMessage,
    Steer,
}

/// Place the exact computed digest in the selected retained payload.
#[cfg_attr(verus_keep_ghost, verus_spec(intent => ensures operation_payload_projection(kind, digest, intent)))]
pub fn operation_payload_from_digest(
    kind: OperationPayloadKind,
    digest: String,
) -> AgentOperationIntent {
    match kind {
        OperationPayloadKind::SendMessage => AgentOperationIntent::SendMessage {
            payload_sha256: digest,
        },
        OperationPayloadKind::Steer => AgentOperationIntent::Steer {
            payload_sha256: digest,
        },
    }
}

impl AgentOperationIntent {
    // formal: core — Hash the original UTF-8 content bytes and retain the digest as SendMessage. | agent_operation::operation_payload_from_digest
    pub fn send_message(content: &str) -> Self {
        operation_payload_from_digest(
            OperationPayloadKind::SendMessage,
            hex_sha256(content.as_bytes()),
        )
    }

    // formal: core — Hash the original UTF-8 content bytes and retain the digest as Steer. | agent_operation::operation_payload_from_digest
    pub fn steer(content: &str) -> Self {
        operation_payload_from_digest(OperationPayloadKind::Steer, hex_sha256(content.as_bytes()))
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

    /// Return the exact kind of the original typed payload variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures operation_intent_kind_rule(self, kind)))]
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

    // formal: core — Forward the actual intent fields and the URL check to the checked validation. | agent_operation::intent_validation::validate_operation_intent
    fn validate(&self) -> Result<(), SandboxModelError> {
        use intent_validation::{validate_operation_intent, IntentValidation};

        use service_origin::{refresh_origin_parse_input, ObservedServiceOrigin, ServiceOriginParts};

        let parsed_origin;
        let input = match self {
            Self::RefreshContext {
                service_origin,
                revision,
                readiness_receipt,
                guidance,
                previous_guidance,
                settings,
                working_directory,
            } => {
                let origin = match refresh_origin_parse_input(*revision, service_origin.as_deref())? {
                    None => None,
                    Some(original) => {
                        parsed_origin = url::Url::parse(original).ok();
                        Some(ObservedServiceOrigin {
                            original,
                            parts: parsed_origin.as_ref().map(|url| ServiceOriginParts {
                                scheme: url.scheme(),
                                host: url.host_str(),
                                username: url.username(),
                                password: url.password(),
                                path: url.path(),
                                query: url.query(),
                                fragment: url.fragment(),
                            }),
                        })
                    }
                };
                IntentValidation::Refresh {
                    origin,
                    revision: *revision,
                    readiness_receipt,
                    guidance,
                    previous_guidance,
                    settings,
                    working_directory: working_directory.as_deref(),
                }
            }
            Self::UpdateSettings { settings, previous } => IntentValidation::Settings {
                settings,
                previous: previous.as_ref(),
            },
            Self::SendMessage { payload_sha256 } | Self::Steer { payload_sha256 } => {
                IntentValidation::Payload(payload_sha256)
            }
            Self::Interrupt => IntentValidation::Interrupt,
            Self::AnswerApproval { approval_id, .. } => IntentValidation::Approval(approval_id),
        };
        validate_operation_intent(input)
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
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure::operation_failure_validation_rule(self, result)))]
    fn validate(&self) -> Result<(), SandboxModelError> {
        failure::validate_operation_failure(self)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentOperationRecord {
    pub sequence: u64,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    pub intent: AgentOperationIntent,
    pub state: AgentOperationDelivery,
    pub dispatch_fenced_at: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub write_confirmed_at: Option<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub execution_observed_at: Option<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub failed_at: Option<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub failure: Option<AgentOperationFailure>,
}

impl AgentOperationRecord {
    // formal: core — Build the exact fenced record from the caller inputs, then run the original validation. | agent_operation::record_validation::initial_operation_record
    pub fn new(
        sequence: u64,
        runtime_generation: u64,
        turn_sequence: u64,
        intent: AgentOperationIntent,
        dispatch_fenced_at: String,
    ) -> Result<Self, SandboxModelError> {
        let record = record_validation::initial_operation_record(
            sequence,
            runtime_generation,
            turn_sequence,
            intent,
            dispatch_fenced_at,
        );
        record.validate()?;
        Ok(record)
    }

    // formal: core — Validate intent first, then pass the actual counters, timestamps and failure evidence to the checked record rule. | agent_operation::record_validation::validate_operation_record
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        use record_validation::{validate_operation_record, OperationRecordEvidence};

        self.intent.validate()?;
        validate_operation_record(OperationRecordEvidence {
            sequence: self.sequence,
            runtime_generation: self.runtime_generation,
            turn_sequence: self.turn_sequence,
            state: self.state,
            dispatch_fenced_at: &self.dispatch_fenced_at,
            write_confirmed_at: self.write_confirmed_at.as_deref(),
            execution_observed_at: self.execution_observed_at.as_deref(),
            failed_at: self.failed_at.as_deref(),
            failure: self.failure.as_ref(),
        })
    }

    // formal: core — Apply checked write custody and the original write stamp before validation. | agent_operation::confirmation::confirm_operation_delivery
    pub fn mark_write_confirmed(&mut self, at: String) -> Result<(), SandboxModelError> {
        confirmation::confirm_operation_delivery(
            confirmation::OperationConfirmation::Write,
            &mut self.state,
            &mut self.write_confirmed_at,
            &mut self.failed_at,
            &mut self.failure,
            at,
        )?;
        self.validate()
    }

    // formal: core — Apply checked execution custody and the original execution stamp before validation. | agent_operation::confirmation::confirm_operation_delivery
    pub fn mark_execution_observed(&mut self, at: String) -> Result<(), SandboxModelError> {
        confirmation::confirm_operation_delivery(
            confirmation::OperationConfirmation::Execution,
            &mut self.state,
            &mut self.execution_observed_at,
            &mut self.failed_at,
            &mut self.failure,
            at,
        )?;
        self.validate()
    }

    // formal: core — Apply the checked pre-write failure before validating the resulting record. | agent_operation::terminal_delivery::record_operation_terminal_delivery
    pub fn mark_pre_write_failed(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        terminal_delivery::record_operation_terminal_delivery(
            terminal_delivery::OperationTerminalDisposition::PreWriteFailed,
            &mut self.state,
            &mut self.failed_at,
            &mut self.failure,
            failure,
        )?;
        self.validate()
    }

    /// Record an original runtime's proof that it never admitted this send.
    #[doc(hidden)]
    // formal: core — Record the end that the proved rule gives this send. | open_send_rules::send_end
    pub fn mark_never_received(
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

    // formal: core — Apply the checked recovery requirement before validating the resulting record. | agent_operation::terminal_delivery::record_operation_terminal_delivery
    pub fn require_recovery(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        terminal_delivery::record_operation_terminal_delivery(
            terminal_delivery::OperationTerminalDisposition::RecoveryRequired,
            &mut self.state,
            &mut self.failed_at,
            &mut self.failure,
            failure,
        )?;
        self.validate()
    }

    /// Explicit recovery for the legacy retired-link classification bug.
    /// Both emitters of this exact SendMessage error returned before writing
    /// the prompt frame. Never infer non-delivery from silence or other errors.
    /// The operator must still fence the original Agent/turn and preserve its
    /// message, history and runtime; this method does not retry any input.
    // formal: core — Validate then require exact retired-link evidence before recording the checked pre-write failure and validating again. | agent_operation::terminal_delivery::record_retired_prompt_failure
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
        terminal_delivery::record_retired_prompt_failure(
            &mut self.state,
            &mut self.failed_at,
            &mut self.failure,
            at,
        )?;
        self.validate()
    }

    // formal: core — Delegates the current state and HoldDispatch action to permits_operation_delivery.
    pub const fn blocks_dispatch(&self) -> bool {
        permits_operation_delivery(self.state, OperationDeliveryAction::HoldDispatch)
    }

    /// Retire an unresolved write when its runtime is gone, preserving uncertainty.
    // formal: core — Apply checked runtime loss before validating the resulting record. | agent_operation::terminal_delivery::record_operation_terminal_delivery
    pub fn retire_lost_runtime(
        &mut self,
        failure: AgentOperationFailure,
    ) -> Result<(), SandboxModelError> {
        terminal_delivery::record_operation_terminal_delivery(
            terminal_delivery::OperationTerminalDisposition::RuntimeLost,
            &mut self.state,
            &mut self.failed_at,
            &mut self.failure,
            failure,
        )?;
        self.validate()
    }
}

// formal: core — Check the retained digest with the shared lowercase hexadecimal rule. | agent_operation::admission::valid_operation_digest
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures admission::operation_digest_shape(value, valid)))]
fn valid_sha256(value: &str) -> bool {
    admission::valid_operation_digest(value)
}

// formal: no decision — Render the sha2::Sha256 library digest in lowercase hexadecimal.
fn hex_sha256(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}
