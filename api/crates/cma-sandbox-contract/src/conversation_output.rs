//! ACP conversation vocabulary.
//!
//! Published schema types are re-exported directly so the adapter cannot drift
//! from the protocol spoken by the bridge.

pub use cma_runtime_wire::conversation::PermissionLocator;

pub use crate::conversation_channel::{
    ConversationChannel, ConversationInputGuard, ConversationInputSender, ConversationSendOutcome,
    ConversationSettingsSupport,
};
pub use agent_client_protocol_schema::v1::{
    AvailableCommand, AvailableCommandsUpdate, ContentBlock, ContentChunk, MessageId,
    PermissionOption, PermissionOptionId, PermissionOptionKind, PromptResponse,
    RequestPermissionRequest, SessionId as ConversationId, SessionUpdate,
    StopReason as TurnStopReason, ToolCall, ToolCallContent, ToolCallId, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields, ToolKind, Usage as TurnUsage, UsageUpdate,
};

pub use crate::conversation::{
    reported_tool_exit_code, ConversationInput, PermissionDecision, PermissionRequest,
    TurnEvidence, TurnScopedEvidence,
};

/// One ordered update from the ACP conversation.
#[derive(Debug, Clone)]
pub enum ConversationUpdate {
    /// Immutable domain storage whose reservation follows every shared owner.
    RetainedEffect(crate::RuntimeOutputUpdate),
    /// One ordered runtime frame. A protocol-only frame still needs a durable cursor.
    RuntimeOutput {
        receipt: crate::RuntimeOutputReceipt,
        update: Option<crate::RuntimeOutputUpdate>,
    },
    WithoutPromptEvidence(Box<ConversationUpdate>),
    Said(SessionUpdate),
    Metadata(crate::ConversationMetadata),
    Usage(crate::ConversationUsage),
    Asked(PermissionRequest),
    TurnEnded(PromptResponse),
    /// A terminal response correlated to one already admitted prompt.
    TurnEndedForPrompt {
        prompt_id: crate::PromptIdentity,
        response: PromptResponse,
    },
    Lost {
        frames: u64,
    },
    Failed {
        message: String,
        capability: Option<String>,
    },
    /// A terminal failure correlated to one already admitted prompt.
    FailedForPrompt {
        prompt_id: crate::PromptIdentity,
        message: String,
        capability: Option<String>,
    },
    SignInRequired {
        url: String,
        code: Option<String>,
        message: Option<String>,
    },
}

impl ConversationUpdate {
    /// Borrow the complete delivery even through an immutable outer envelope.
    pub fn delivery(&self) -> crate::runtime_output::RuntimeOutputDelivery<'_> {
        match self {
            Self::RetainedEffect(update) => update.delivery(),
            Self::RuntimeOutput { receipt, update } => {
                crate::runtime_output::RuntimeOutputDelivery {
                    receipt: Some(receipt),
                    effect: update.as_deref().map(Self::effect),
                }
            }
            update => crate::runtime_output::RuntimeOutputDelivery {
                receipt: None,
                effect: Some(update),
            },
        }
    }

    /// Borrow the delivery receipt even through an immutable outer envelope.
    pub fn delivery_receipt(&self) -> Option<&crate::RuntimeOutputReceipt> {
        self.delivery().receipt
    }

    /// Borrow a domain effect without separating it from its storage owner.
    pub fn effect(&self) -> &Self {
        match self {
            Self::RetainedEffect(update) => update.effect(),
            update => update,
        }
    }

    pub fn without_prompt_evidence(self) -> Self {
        match self {
            already @ Self::WithoutPromptEvidence(_) => already,
            update => Self::WithoutPromptEvidence(Box::new(update)),
        }
    }

    pub fn turn_evidence(&self) -> Option<TurnEvidence> {
        match self {
            Self::RetainedEffect(update) => update.turn_evidence(),
            Self::RuntimeOutput { update, .. } => update.as_deref().and_then(Self::turn_evidence),
            Self::WithoutPromptEvidence(_) => None,
            Self::Said(SessionUpdate::AgentMessageChunk(_)) => {
                Some(TurnEvidence::Activity(TurnScopedEvidence::AgentMessage))
            }
            Self::Said(SessionUpdate::ToolCall(_)) => {
                Some(TurnEvidence::Activity(TurnScopedEvidence::ToolCallStarted))
            }
            Self::Said(SessionUpdate::ToolCallUpdate(_)) => {
                Some(TurnEvidence::Activity(TurnScopedEvidence::ToolCallUpdated))
            }
            Self::Asked(_) => Some(TurnEvidence::Activity(
                TurnScopedEvidence::ApprovalRequested,
            )),
            Self::TurnEnded(_) => Some(TurnEvidence::TerminalResult),
            Self::TurnEndedForPrompt { .. } => Some(TurnEvidence::TerminalResult),
            Self::Failed { .. } => Some(TurnEvidence::TerminalFailure),
            Self::FailedForPrompt { .. } => Some(TurnEvidence::TerminalFailure),
            Self::Said(_)
            | Self::Metadata(_)
            | Self::Usage(_)
            | Self::Lost { .. }
            | Self::SignInRequired { .. } => None,
        }
    }
}
