use cma_sandbox_domain::SandboxModelError;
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

// Rule — The retained digest must equal the digest of the supplied content byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures queued_message_digest_rule(stored, computed, matches)))]
pub fn queued_message_digest_matches(stored: &str, computed: &str) -> bool {
    stored == computed
}

// Rule — The parsed origin names the same sequence when positive and refuses zero.
#[cfg_attr(verus_keep_ghost, verus_spec(origin => ensures queued_message_origin_rule(sequence, origin)))]
pub fn queued_message_origin_number(sequence: u64) -> Option<u64> {
    if sequence == 0 {
        None
    } else {
        Some(sequence)
    }
}

// formal: blocked — Render the supplied sequence with the retained queue-origin prefix. | retained origin | The std::fmt implementation reached by format! lacks typed call evidence for decimal rendering. | queued_message::queued_origins_keep_the_retained_parse_boundary
pub fn queued_message_origin(sequence: u64) -> String {
    format!("{QUEUED_MESSAGE_ORIGIN_PREFIX}{sequence}")
}

// formal: blocked — Parse a retained queue-origin key and refuse zero. | retained origin | str::strip_prefix and u64::from_str perform the retained lexical parsing. queued_message_origin_number proves the accepted value and refusal after parsing. | queued_message::queued_origins_keep_the_retained_parse_boundary
pub fn queued_message_origin_sequence(origin: &str) -> Option<u64> {
    let sequence = origin
        .strip_prefix(QUEUED_MESSAGE_ORIGIN_PREFIX)?
        .parse()
        .ok()?;
    queued_message_origin_number(sequence)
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

    // formal: blocked — Validate the retained message and its fence. | retained queue record | Verus lacks a contract for Sha256::digest and its LowerHex formatter here. queued_message_content_valid, queued_message_fence_valid and queued_message_digest_matches prove the plain-data checks. RFC 3339 parsing uses the existing cma-types rule. | queued_message::queued_records_refuse_invalid_content_or_fence_shape
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let fence_shape = queued_message_fence_valid(self.state, self.dispatch_fenced_at.is_some());
        if !queued_message_content_valid(self.sequence, &self.content)
            || !queued_message_digest_matches(
                &self.payload_sha256,
                &hex_sha256(self.content.as_bytes()),
            )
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
