use crate::SandboxModelError;
use cma_types::seconds_from_rfc3339;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_message_spec.rs");

pub const MAX_QUEUED_AGENT_MESSAGES: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_AGENT_MESSAGE_BYTES: usize = 256 * 1024;
pub const QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS: u64 = 15 * 60;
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

// Rule — A retained queue item needs a positive sequence and nonblank content of at most 256 KiB.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures queued_message_content_rule(sequence, content, valid)))]
pub fn queued_message_content_valid(sequence: u64, content: &str) -> bool {
    sequence > 0
        && content.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool => ensures nonblank == !character.is_whitespace()))]
            |character: char| !character.is_whitespace(),
        )
        && content.as_bytes().len() <= MAX_AGENT_MESSAGE_BYTES
}

// Rule — Only a queued item has no dispatch fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures queued_message_fence_rule(state, has_fence, valid)))]
pub fn queued_message_fence_valid(state: QueuedMessageState, has_fence: bool) -> bool {
    matches!(state, QueuedMessageState::Queued) != has_fence
}

// Rule — All supplied times must parse, and only a queued record has no dispatch fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures queued_message_times_rule(state, admitted_at, fence_at, valid)))]
pub fn queued_message_times_valid(
    state: QueuedMessageState,
    admitted_at: Option<u64>,
    fence_at: Option<Option<u64>>,
) -> bool {
    admitted_at.is_some()
        && queued_message_fence_valid(state, fence_at.is_some())
        && !matches!(fence_at, Some(None))
}

// Rule — The retained digest must equal the digest of the supplied content byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures queued_message_digest_rule(stored, computed, matches)))]
pub fn queued_message_digest_matches(stored: &str, computed: &str) -> bool {
    stored == computed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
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

impl PartialEq for QueuedAgentMessage {
    // formal: core — Compare the exact retained message with its observed dispatch timestamp. | queued_message::same_queued_agent_message
    fn eq(&self, other: &Self) -> bool {
        same_queued_agent_message(self, other)
    }
}

// Rule — Match every retained queue field, including the payload alongside its stored digest and the optional dispatch timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_queued_agent_message_rule(left, right, equal)))]
pub fn same_queued_agent_message(left: &QueuedAgentMessage, right: &QueuedAgentMessage) -> bool {
    left.sequence == right.sequence
        && left.content.as_str() == right.content.as_str()
        && left.payload_sha256.as_str() == right.payload_sha256.as_str()
        && left.admitted_at.as_str() == right.admitted_at.as_str()
        && left.state as u8 == right.state as u8
        && match (&left.dispatch_fenced_at, &right.dispatch_fenced_at) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
}

// formal: no decision — Compute and render the digest with the existing library.
fn hex_sha256(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

impl QueuedAgentMessage {
    // formal: core — Build the initial record with the supplied content, its digest and no fence, then validate it. | queued_message::queued_message_content_valid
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

    // formal: core — Check content and exact digest, then apply the parsed-time and fence rule. | queued_message::queued_message_times_valid
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let valid_content = queued_message_content_valid(self.sequence, &self.content)
            && queued_message_digest_matches(
                &self.payload_sha256,
                &hex_sha256(self.content.as_bytes()),
            );
        let valid = valid_content && {
            let admitted_at = seconds_from_rfc3339(&self.admitted_at);
            let fence_at = admitted_at.and_then(|_| {
                self.dispatch_fenced_at.as_deref().map(seconds_from_rfc3339)
            });
            queued_message_times_valid(self.state, admitted_at, fence_at)
        };
        valid.then_some(()).ok_or_else(|| {
            SandboxModelError::invalid_value("agent.conversation.queued_messages")
        })
    }

    // formal: core — Apply the dispatch operation with the supplied timestamp. | queued_message::queued_message_transition
    pub fn fence_dispatch(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::FenceDispatch(at))
    }

    // formal: core — Apply the delivery operation to the retained record. | queued_message::queued_message_transition
    pub fn mark_delivered(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::Deliver)
    }

    // formal: core — Apply delivery when execution confirms the queued message. | queued_message::queued_message_transition
    pub fn mark_execution_observed(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::Deliver)
    }

    // formal: core — Apply the recovery operation to the retained record. | queued_message::queued_message_transition
    pub fn require_recovery(&mut self) -> Result<(), SandboxModelError> {
        self.apply_transition(QueuedMessageAction::RequireRecovery)
    }

    // formal: core — Apply the retry operation to the retained record. | queued_message::queued_message_transition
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
