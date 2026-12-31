use crate::first_message_shape::{
    same_first_message_failure, valid_first_message_format, valid_first_message_shape,
    valid_first_message_text, valid_initial_first_message, FirstMessageFailureShape,
    FirstMessageFormat, FirstMessageRecordView, FirstMessageShape, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES,
};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
use sha2::{Digest, Sha256};

use crate::trigger_first_message_binding::TriggerFirstMessageBinding;
use crate::SandboxModelError;

mod startup;

pub use crate::first_message_shape::{FirstMessageDelivery, MAX_FIRST_MESSAGE_BYTES};

#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstMessageFailure {
    pub code: String,
    pub detail: String,
    pub retryable: bool,
    pub occurred_at: String,
}

impl PartialEq for FirstMessageFailure {
    // formal: core — Compare the exact borrowed fields of the retained failure. | first_message_shape::same_first_message_failure
    fn eq(&self, other: &Self) -> bool {
        same_first_message_failure(&self.validation_view(), &other.validation_view())
    }
}

impl FirstMessageFailure {
    pub fn new(
        code: impl Into<String>,
        detail: impl Into<String>,
        retryable: bool,
        occurred_at: impl Into<String>,
    ) -> Result<Self, SandboxModelError> {
        let failure = Self {
            code: code.into(),
            detail: detail.into(),
            retryable,
            occurred_at: occurred_at.into(),
        };
        failure.validate()?;
        Ok(failure)
    }

    // formal: no decision — Borrow the stored failure fields without changing them.
    fn validation_view(&self) -> FirstMessageFailureShape<'_> {
        FirstMessageFailureShape {
            code: &self.code,
            detail: &self.detail,
            retryable: self.retryable,
            occurred_at: &self.occurred_at,
        }
    }

    // formal: core — Preserve the model error for a refused first-message failure.
    fn validate(&self) -> Result<(), SandboxModelError> {
        valid_first_message_format(FirstMessageFormat::Failure(&self.validation_view()))
            .then_some(())
            .ok_or_else(|| {
                SandboxModelError::invalid_value("agent.conversation.first_message.failure")
            })
    }
}

/// Recorded at admission; legacy messages without this field remain unknown.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstMessagePurpose {
    Setup,
    Task,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "FirstMessagePurpose",
    rename = "FirstMessagePurpose",
    rename_all = "snake_case"
)]
enum FirstMessagePurposeWire {
    Setup,
    Task,
}

impl Serialize for FirstMessagePurpose {
    // formal: no decision — Serde emits the retained setup or task tag.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FirstMessagePurposeWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for FirstMessagePurpose {
    // formal: no decision — Serde decodes the retained setup and task tags.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        FirstMessagePurposeWire::deserialize(deserializer)
    }
}

pub struct FirstMessagePreparation {
    pub purpose: FirstMessagePurpose,
    pub desktop: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstMessageRecord {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub desktop: bool,
    #[serde(skip)]
    pub common_binding: Option<TriggerFirstMessageBinding>,
    pub origin_key: String,
    pub text: String,
    pub payload_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<FirstMessagePurpose>,
    pub state: FirstMessageDelivery,
    pub attempt: u32,
    pub recovery_generation: u32,
    pub fence_sequence: u64,
    /// Agent work-authority fence that admitted this dispatch, not a runtime generation.
    #[serde(default)]
    pub dispatch_generation: u64,
    pub queued_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_fenced_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_confirmed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<FirstMessageFailure>,
}

impl FirstMessageRecord {
    pub fn new(
        origin_key: impl Into<String>,
        text: impl Into<String>,
        queued_at: impl Into<String>,
    ) -> Result<Self, SandboxModelError> {
        let text = text.into();
        let record = Self {
            desktop: false,
            common_binding: None,
            origin_key: origin_key.into(),
            payload_sha256: hex_sha256(text.as_bytes()),
            purpose: Some(FirstMessagePurpose::Task),
            text,
            state: FirstMessageDelivery::Queued,
            attempt: 0,
            recovery_generation: 0,
            fence_sequence: 0,
            dispatch_generation: 0,
            queued_at: queued_at.into(),
            dispatch_fenced_at: None,
            write_confirmed_at: None,
            execution_observed_at: None,
            completed_at: None,
            failed_at: None,
            turn_sequence: None,
            failure: None,
        };
        record.validate()?;
        Ok(record)
    }

    // formal: no decision — Borrow the stored delivery fields in their original positions.
    fn delivery_shape(&self) -> FirstMessageShape<'_> {
        FirstMessageShape {
            state: self.state,
            attempt: self.attempt,
            recovery_generation: self.recovery_generation,
            fence_sequence: self.fence_sequence,
            dispatch_generation: self.dispatch_generation,
            turn_sequence: self.turn_sequence,
            dispatch_fenced_at: self.dispatch_fenced_at.as_deref(),
            write_confirmed_at: self.write_confirmed_at.as_deref(),
            execution_observed_at: self.execution_observed_at.as_deref(),
            completed_at: self.completed_at.as_deref(),
            failed_at: self.failed_at.as_deref(),
            failure: self
                .failure
                .as_ref()
                .map(FirstMessageFailure::validation_view),
        }
    }

    /// Check that the retained message is queued and has never issued a dispatch.
    // formal: core — Apply the initial admission rule to the stored delivery fields. | first_message_shape::valid_initial_first_message
    pub fn has_initial_delivery(&self) -> bool {
        valid_initial_first_message(&self.delivery_shape())
    }

    /// Borrow the exact stored record and compute its payload digest when its text is in bounds.
    // formal: blocked — sha2::Sha256 and hexadecimal formatting | first_message_text_matches and first_message_format_matches | first_message_and_paused_queue_validate_content_digests
    pub fn validation_evidence(&self) -> (FirstMessageRecordView<'_>, Option<String>) {
        let record = FirstMessageRecordView {
            origin_key: &self.origin_key,
            text: &self.text,
            payload_sha256: &self.payload_sha256,
            queued_at: &self.queued_at,
            delivery: self.delivery_shape(),
        };
        let digest =
            if valid_first_message_text(record.origin_key, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES)
                && valid_first_message_text(record.text, MAX_FIRST_MESSAGE_BYTES)
            {
                Some(hex_sha256(record.text.as_bytes()))
            } else {
                None
            };
        (record, digest)
    }

    // formal: blocked — SHA-256 through validation_evidence | first_message_format_matches and first_message_shape_matches | first_message_walks_the_positive_evidence_states
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let (record, computed_digest) = self.validation_evidence();
        if !valid_first_message_format(FirstMessageFormat::Record(
            &record,
            computed_digest.as_deref(),
        )) {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message",
            ));
        }
        valid_first_message_shape(&record.delivery)
            .then_some(())
            .ok_or_else(|| {
                SandboxModelError::invalid_value("agent.conversation.first_message.state")
            })
    }

    pub fn fence_dispatch(
        &mut self,
        turn_sequence: u64,
        fence_sequence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.fence_dispatch_for(turn_sequence, fence_sequence, fence_sequence, at)
    }

    pub fn fence_dispatch_for(
        &mut self,
        turn_sequence: u64,
        fence_sequence: u64,
        dispatch_generation: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if self.state != FirstMessageDelivery::Queued
            || (self.common_binding.is_some()
                && (self.attempt != 0 || self.recovery_generation != 0))
            || turn_sequence == 0
            || fence_sequence == 0
            || dispatch_generation == 0
            || self
                .turn_sequence
                .is_some_and(|existing| existing != turn_sequence)
        {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.dispatch_fence",
            ));
        }
        let attempt = self
            .attempt
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("first_message.attempt"))?;
        self.state = FirstMessageDelivery::DispatchFenced;
        self.attempt = attempt;
        self.fence_sequence = fence_sequence;
        self.dispatch_generation = dispatch_generation;
        self.dispatch_fenced_at = Some(at);
        self.turn_sequence = Some(turn_sequence);
        self.validate()
    }

    pub fn mark_write_confirmed(&mut self, at: String) -> Result<(), SandboxModelError> {
        if self.common_binding.is_some() && self.state == FirstMessageDelivery::RecoveryRequired {
            self.failed_at = None;
            self.failure = None;
        } else {
            self.require_state(FirstMessageDelivery::DispatchFenced)?;
        }
        self.state = FirstMessageDelivery::WriteConfirmed;
        self.write_confirmed_at = Some(at);
        self.validate()
    }

    pub fn mark_execution_observed(&mut self, at: String) -> Result<(), SandboxModelError> {
        if !matches!(
            self.state,
            FirstMessageDelivery::DispatchFenced
                | FirstMessageDelivery::WriteConfirmed
                | FirstMessageDelivery::RecoveryRequired
        ) {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.execution",
            ));
        }
        self.failed_at = None;
        self.failure = None;
        self.state = FirstMessageDelivery::ExecutionObserved;
        self.execution_observed_at = Some(at);
        self.validate()
    }

    pub fn complete(&mut self, at: String) -> Result<(), SandboxModelError> {
        if !matches!(
            self.state,
            FirstMessageDelivery::DispatchFenced
                | FirstMessageDelivery::WriteConfirmed
                | FirstMessageDelivery::ExecutionObserved
                | FirstMessageDelivery::RecoveryRequired
        ) {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.completion",
            ));
        }
        self.failed_at = None;
        self.failure = None;
        self.state = FirstMessageDelivery::Completed;
        self.completed_at = Some(at);
        self.validate()
    }

    pub fn fail(&mut self, failure: FirstMessageFailure) -> Result<(), SandboxModelError> {
        if !matches!(
            self.state,
            FirstMessageDelivery::DispatchFenced
                | FirstMessageDelivery::WriteConfirmed
                | FirstMessageDelivery::ExecutionObserved
                | FirstMessageDelivery::RecoveryRequired
        ) {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.failure",
            ));
        }
        self.state = FirstMessageDelivery::Failed;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    pub fn require_recovery(
        &mut self,
        failure: FirstMessageFailure,
    ) -> Result<(), SandboxModelError> {
        if !matches!(
            self.state,
            FirstMessageDelivery::DispatchFenced | FirstMessageDelivery::WriteConfirmed
        ) {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.recovery",
            ));
        }
        self.state = FirstMessageDelivery::RecoveryRequired;
        self.failed_at = Some(failure.occurred_at.clone());
        self.failure = Some(failure);
        self.validate()
    }

    pub fn retry_after_pre_write_failure(&mut self) -> Result<(), SandboxModelError> {
        if self.common_binding.is_some() {
            return Err(SandboxModelError::invalid_value(
                "first_message.common_retry",
            ));
        }
        self.require_state(FirstMessageDelivery::DispatchFenced)?;
        self.state = FirstMessageDelivery::Queued;
        self.dispatch_fenced_at = None;
        self.dispatch_generation = 0;
        self.validate()
    }

    pub fn authorize_recovery(
        &mut self,
        payload_sha256: &str,
        duplicate_execution_acknowledged: bool,
        queued_at: String,
    ) -> Result<(), SandboxModelError> {
        if self.state != FirstMessageDelivery::RecoveryRequired
            || self.common_binding.is_some()
            || payload_sha256 != self.payload_sha256
            || !duplicate_execution_acknowledged
        {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.recovery_authorization",
            ));
        }
        self.recovery_generation = self
            .recovery_generation
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("first_message.recovery_generation"))?;
        self.state = FirstMessageDelivery::Queued;
        self.queued_at = queued_at;
        self.dispatch_fenced_at = None;
        self.dispatch_generation = 0;
        self.write_confirmed_at = None;
        self.execution_observed_at = None;
        self.failed_at = None;
        self.turn_sequence = None;
        self.failure = None;
        self.validate()
    }

    pub const fn is_terminal(&self) -> bool {
        matches!(
            self.state,
            FirstMessageDelivery::Completed | FirstMessageDelivery::Failed
        )
    }

    pub fn fail_runtime_loss(&mut self, at: String) -> Result<(), SandboxModelError> {
        if self.is_terminal() {
            return Ok(());
        }
        self.state = FirstMessageDelivery::Failed;
        self.failed_at = Some(at.clone());
        self.failure = Some(FirstMessageFailure::new(
            "runtime_lost",
            "the runtime was lost before the first message completed",
            false,
            at,
        )?);
        self.validate()
    }

    pub fn fail_common_before_dispatch(&mut self, at: String) -> Result<(), SandboxModelError> {
        if self.common_binding.is_none()
            || self.state != FirstMessageDelivery::Queued
            || self.attempt != 0
        {
            return Err(SandboxModelError::invalid_value(
                "first_message.common_failure",
            ));
        }
        self.state = FirstMessageDelivery::Failed;
        self.failed_at = Some(at.clone());
        self.failure = Some(FirstMessageFailure::new(
            "trigger_command_refused_before_dispatch",
            "the accepted Trigger command ended before its first prompt was dispatched",
            false,
            at,
        )?);
        self.validate()
    }
    fn require_state(&self, expected: FirstMessageDelivery) -> Result<(), SandboxModelError> {
        (self.state == expected).then_some(()).ok_or_else(|| {
            SandboxModelError::invalid_value("agent.conversation.first_message.state")
        })
    }
}

fn hex_sha256(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}
