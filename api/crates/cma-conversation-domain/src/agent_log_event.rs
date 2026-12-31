//! The committed Agent log facts that conversation rules read.

use cma_types::AgentId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// One committed entry of an Agent log.
pub trait AgentLogRecord {
    fn agent_id(&self) -> &AgentId;
    fn sequence(&self) -> u64;
    fn appended_at(&self) -> &str;
    fn event(&self) -> AgentLogEvent<'_>;
}

/// The kind of a log entry, with the identifiers that conversation rules compare.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentLogEvent<'a> {
    OwnerMessage,
    AgentMessage,
    TurnStarted { turn_sequence: u64 },
    TurnCompleted { turn_sequence: u64 },
    TurnFailed { turn_sequence: u64 },
    TurnInterrupted { turn_sequence: u64 },
    ApprovalRequested { approval_id: &'a str },
    ApprovalResolved { approval_id: &'a str },
    ToolCallStarted,
    ToolCallUpdated,
    ToolOutputReported,
    ConversationGap,
    Stopped,
    Deleted,
    Other,
}
