
pub use cma_runtime_wire::conversation::PermissionLocator;

pub use cma_sandbox_contract::conversation_channel::{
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

pub use cma_sandbox_contract::conversation::{
    reported_tool_exit_code, ConversationInput, PermissionDecision, PermissionRequest,
    TurnEvidence, TurnScopedEvidence,
};
pub use cma_sandbox_contract::conversation_output::{
    has_reported_initial_output, reported_tool_call_text, reported_tool_text, ConversationUpdate,
};

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "deliverable_output_tests.rs"]
mod deliverable_output_tests;
