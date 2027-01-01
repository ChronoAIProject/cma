use agent_client_protocol_schema::v1::{
    ContentBlock, RequestPermissionRequest, SessionUpdate, ToolCallId, ToolKind,
};
use cma_runtime_wire::conversation::PermissionLocator;

mod exit_code;
#[cfg(verus_keep_ghost)]
include!("conversation_spec.rs");

/// Read the process result reported by the provider independently of its text.
// formal: core — Read a signed 32-bit exit code from execute calls and update frames with execute or unspecified kind. | ACP and JSON boundary | ACP variants and JSON number access supply the frame and optional 64-bit exit code. | conversation::exit_code::reported_exit_code
pub fn reported_tool_exit_code(update: &SessionUpdate) -> Option<(&ToolCallId, i32)> {
    use exit_code::{ToolExitCodeFrame, ToolExitCodeKind};

    let (id, frame) = match update {
        SessionUpdate::ToolCall(call) => {
            let kind = if call.kind == ToolKind::Execute {
                ToolExitCodeKind::Execute
            } else {
                ToolExitCodeKind::Other
            };
            let raw_exit_code = call
                .raw_output
                .as_ref()
                .and_then(|output| output.get("exit_code"))
                .and_then(serde_json::Value::as_i64);
            (
                Some(&call.tool_call_id),
                ToolExitCodeFrame::ToolCall {
                    kind,
                    raw_exit_code,
                },
            )
        }
        SessionUpdate::ToolCallUpdate(update) => {
            let kind = update.fields.kind.as_ref().map(|kind| {
                if *kind == ToolKind::Execute {
                    ToolExitCodeKind::Execute
                } else {
                    ToolExitCodeKind::Other
                }
            });
            let raw_exit_code = update
                .fields
                .raw_output
                .as_ref()
                .and_then(|output| output.get("exit_code"))
                .and_then(serde_json::Value::as_i64);
            (
                Some(&update.tool_call_id),
                ToolExitCodeFrame::ToolCallUpdate {
                    kind,
                    raw_exit_code,
                },
            )
        }
        _ => (None, ToolExitCodeFrame::Other),
    };
    let code = exit_code::reported_exit_code(frame)?;
    Some((id?, code))
}

/// A decision the agent is blocked on.
#[derive(Debug, Clone)]
pub struct PermissionRequest {
    pub id: String,
    pub locator: Option<PermissionLocator>,
    pub request: RequestPermissionRequest,
}

/// What an owner decided about a permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny,
    Abort,
}

/// Input sent toward one ACP conversation.
#[derive(Debug, Clone)]
pub enum ConversationInput {
    /// Absolute live settings, acknowledged only after each ACP operation succeeds.
    Configure {
        model: String,
        reasoning_effort: crate::ReasoningEffort,
        permission: crate::PermissionLevel,
        system_prompt: Option<String>,
    },
    RefreshContext {
        service_origin: Option<String>,
        operation_sequence: u64,
        readiness_receipt: String,
        previous_guidance: Vec<String>,
        working_directory: Option<String>,
        guidance: String,
        model: String,
        reasoning_effort: crate::ReasoningEffort,
        permission: crate::PermissionLevel,
    },
    /// Confirm the recorded permission that the attachment left open because a
    /// turn was running. Nothing is written when none is open.
    ConfirmPermission,
    Prompt(Vec<ContentBlock>),
    /// Inject input into the current native turn without starting another prompt.
    Steer(Vec<ContentBlock>),
    RecoverablePrompt {
        content: Vec<ContentBlock>,
        prompt_id: crate::PromptIdentity,
    },
    PermissionAnswer {
        id: String,
        locator: Option<PermissionLocator>,
        decision: PermissionDecision,
    },
    Cancel,
}

/// Prompt-scoped evidence carried by an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TurnScopedEvidence {
    AgentMessage,
    ToolCallStarted,
    ToolCallUpdated,
    ApprovalRequested,
}

impl TurnScopedEvidence {
    pub const ALL: [Self; 4] = [
        Self::AgentMessage,
        Self::ToolCallStarted,
        Self::ToolCallUpdated,
        Self::ApprovalRequested,
    ];
}

/// What one adapter update proves about a prompt turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEvidence {
    Activity(TurnScopedEvidence),
    TerminalResult,
    TerminalFailure,
}
