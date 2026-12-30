use cma_sandbox_domain::SandboxModelError;
use cma_types::seconds_from_rfc3339;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_message_spec.rs");

pub const MAX_QUEUED_AGENT_MESSAGES: usize = 64;
pub const MAX_AGENT_MESSAGE_BYTES: usize = 256 * 1024;
pub const QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS: u64 = 15 * 60;
pub const QUEUED_MESSAGE_RECOVERY_CODE: &str = "dispatch_settlement_missing";
pub const QUEUED_MESSAGE_RECOVERY_DETAIL: &str =
    "the queued-message write outcome was not settled before the dispatch grace elapsed";
const QUEUED_MESSAGE_ORIGIN_PREFIX: &str = "queued-message:";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum QueuedMessageState {
    Queued,
    DispatchFenced,
    Delivered,
    RecoveryRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedMessageAction {
    FenceDispatch(String),
    Deliver,
    RequireRecovery,
    RetryPreWrite,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedMessageFence {
    Keep,
    Replace(Option<String>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedMessageTransition {
    pub state: QueuedMessageState,
    pub fence: QueuedMessageFence,
}

// Rule — Accept only the retained queue transition for the action and specify the exact fence change.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures queued_message_transition_rule(state, action, plan)))]
pub fn queued_message_transition(
    state: QueuedMessageState,
    action: QueuedMessageAction,
) -> Option<QueuedMessageTransition> {
    use QueuedMessageAction::{Deliver, FenceDispatch, RequireRecovery, RetryPreWrite};
    use QueuedMessageState::{Delivered, DispatchFenced, Queued, RecoveryRequired};

    let (state, fence) = match (state, action) {
        (Queued, FenceDispatch(at)) => (DispatchFenced, QueuedMessageFence::Replace(Some(at))),
        (DispatchFenced | RecoveryRequired, Deliver) => (Delivered, QueuedMessageFence::Keep),
        (DispatchFenced, RequireRecovery) => (RecoveryRequired, QueuedMessageFence::Keep),
        (DispatchFenced, RetryPreWrite) => (Queued, QueuedMessageFence::Replace(None)),
        _ => return None,
    };
    Some(QueuedMessageTransition { state, fence })
}

pub fn queued_message_origin(sequence: u64) -> String {
    format!("{QUEUED_MESSAGE_ORIGIN_PREFIX}{sequence}")
}

pub fn queued_message_origin_sequence(origin: &str) -> Option<u64> {
    origin
        .strip_prefix(QUEUED_MESSAGE_ORIGIN_PREFIX)?
        .parse()
        .ok()
        .filter(|sequence| *sequence > 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct QueuedAgentMessage {
    pub sequence: u64,
    pub content: String,
    pub payload_sha256: String,
    pub admitted_at: String,
    pub state: QueuedMessageState,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub dispatch_fenced_at: Option<String>,
}

fn hex_sha256(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

impl QueuedAgentMessage {
    pub fn new(
        sequence: u64,
        content: String,
        admitted_at: String,
    ) -> Result<Self, SandboxModelError> {
        let message = Self {
            sequence,
            payload_sha256: hex_sha256(content.as_bytes()),
            content,
            admitted_at,
            state: QueuedMessageState::Queued,
            dispatch_fenced_at: None,
        };
        message.validate()?;
        Ok(message)
    }

    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let fence_shape = match self.state {
            QueuedMessageState::Queued => self.dispatch_fenced_at.is_none(),
            QueuedMessageState::DispatchFenced
            | QueuedMessageState::Delivered
            | QueuedMessageState::RecoveryRequired => self.dispatch_fenced_at.is_some(),
        };
        if self.sequence == 0
            || self.content.trim().is_empty()
            || self.content.len() > MAX_AGENT_MESSAGE_BYTES
            || self.payload_sha256 != hex_sha256(self.content.as_bytes())
            || seconds_from_rfc3339(&self.admitted_at).is_none()
            || self
                .dispatch_fenced_at
                .as_deref()
                .is_some_and(|value| seconds_from_rfc3339(value).is_none())
            || !fence_shape
        {
            return Err(SandboxModelError::invalid_value(
                "agent.conversation.queued_messages",
            ));
        }
        Ok(())
    }

    pub fn fence_dispatch(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::FenceDispatch(at))
    }

    pub fn mark_delivered(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::Deliver)
    }

    pub fn mark_execution_observed(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::Deliver)
    }

    pub fn require_recovery(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::RequireRecovery)
    }

    pub fn retry_after_pre_write_failure(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::RetryPreWrite)
    }

    // formal: core — Apply the planned state and fence in order before validating the record. | queued_message::queued_message_transition
    fn apply_transition(&mut self, action: QueuedMessageAction) -> Result<(), SandboxModelError> {
        let plan = queued_message_transition(self.state, action).ok_or_else(|| {
            SandboxModelError::invalid_value("agent.conversation.queued_messages.state")
        })?;
        self.state = plan.state;
        if let QueuedMessageFence::Replace(value) = plan.fence {
            self.dispatch_fenced_at = value;
        }
        self.validate()
    }
}
