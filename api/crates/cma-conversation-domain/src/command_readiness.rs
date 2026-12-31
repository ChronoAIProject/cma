use cma_sandbox_domain::command_failure_code::CommandFailureCode;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Readiness observed for a durable command before execution.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandReadiness {
    Ready,
    NeedsPreparation,
    Retry,
    WaitingForActiveTurn,
    WaitingForAttachment,
    Reject(CommandFailureCode),
}
