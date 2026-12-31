//! What an Agent's state and its latest log row say about its task.

use crate::lifecycle_states::{AgentState, SandboxState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("task_progress_spec.rs");

/// The progress of a task, as its owner sees it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskProgress {
    NotStarted,
    Completed,
    Working,
    WaitingApproval,
    Starting,
    Paused,
    Stopped,
    Failed,
    Unknown,
}

/// The latest log row that says something about the task.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskLogEvent {
    Created,
    TurnStarted,
    TurnCompleted,
    TurnFailed,
    TurnInterrupted,
    Other,
}

/// What the completed turn was for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletedTurn {
    /// The first message only prepared the Agent.
    Setup,
    /// The first message was a task.
    Task,
    /// The first message has no recorded purpose.
    Unnamed,
    /// The turn did not belong to the first message.
    Later,
}

// Rule — A failed or stopped task stays so. Any other task follows its Sandbox, and keeps its own progress only while the Sandbox is active.
#[cfg_attr(verus_keep_ghost, verus_spec(shown =>
    ensures task_in_sandbox_rule(own, sandbox, shown),
))]
pub fn task_in_sandbox(own: TaskProgress, sandbox: SandboxState) -> TaskProgress {
    if matches!(own, TaskProgress::Failed | TaskProgress::Stopped) {
        return own;
    }
    match sandbox {
        SandboxState::Active => own,
        SandboxState::Paused | SandboxState::Pausing => TaskProgress::Paused,
        SandboxState::Failed => TaskProgress::Failed,
        SandboxState::Retiring | SandboxState::Retired => TaskProgress::Stopped,
        SandboxState::Provisioning | SandboxState::Reviving | SandboxState::Rotating => {
            TaskProgress::Starting
        }
    }
}

// Rule — Every Agent status except ready names the progress by itself. A ready Agent needs its open work and its log.
#[cfg_attr(verus_keep_ghost, verus_spec(progress =>
    ensures agent_task_rule(status, progress),
))]
pub fn agent_task_progress(status: AgentState) -> Option<TaskProgress> {
    match status {
        AgentState::Ready => None,
        AgentState::Starting | AgentState::Restarting => Some(TaskProgress::Starting),
        AgentState::Working => Some(TaskProgress::Working),
        AgentState::WaitingApproval => Some(TaskProgress::WaitingApproval),
        AgentState::Paused => Some(TaskProgress::Paused),
        AgentState::Stopping | AgentState::Stopped | AgentState::Deleting | AgentState::Deleted => {
            Some(TaskProgress::Stopped)
        }
        AgentState::Failed => Some(TaskProgress::Failed),
    }
}

// Rule — A ready Agent still works while it has pending work, an active turn, an undelivered message, an unconfirmed operation or an open first message.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures open_task_work_rule(pending, active, queued, unconfirmed, first_open, open),
))]
pub fn has_open_task_work(
    pending: bool,
    active: Option<u64>,
    queued: bool,
    unconfirmed: bool,
    first_open: bool,
) -> bool {
    pending || active.is_some() || queued || unconfirmed || first_open
}

// Rule — A log row counts only for its own Agent and up to the head that the Agent has recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(counts =>
    ensures read_head_rule(same_agent, sequence, head, counts),
))]
pub fn inside_recorded_log(same_agent: bool, sequence: u64, head: u64) -> bool {
    same_agent && sequence <= head
}

// Rule — A gap damages a completed turn when it lies between the start and the end of that turn.
#[cfg_attr(verus_keep_ghost, verus_spec(damages =>
    ensures turn_gap_rule(same_agent, turn, gap, completed, damages),
))]
pub fn gap_damages_turn(same_agent: bool, turn: u64, gap: u64, completed: u64) -> bool {
    same_agent && gap > turn && gap < completed
}

// Rule — A completed turn completes the task unless it lost rows or only prepared the Agent. Any other row names its own outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(progress =>
    ensures task_outcome_rule(event, damaged, purpose, progress),
))]
pub fn logged_task_progress(
    event: TaskLogEvent,
    damaged: bool,
    purpose: CompletedTurn,
) -> TaskProgress {
    match event {
        TaskLogEvent::Created => TaskProgress::NotStarted,
        TaskLogEvent::TurnStarted => TaskProgress::Working,
        TaskLogEvent::TurnFailed => TaskProgress::Failed,
        TaskLogEvent::TurnInterrupted => TaskProgress::Stopped,
        TaskLogEvent::Other => TaskProgress::Unknown,
        TaskLogEvent::TurnCompleted if damaged => TaskProgress::Failed,
        TaskLogEvent::TurnCompleted => match purpose {
            CompletedTurn::Setup => TaskProgress::NotStarted,
            CompletedTurn::Unnamed => TaskProgress::Unknown,
            CompletedTurn::Task | CompletedTurn::Later => TaskProgress::Completed,
        },
    }
}
