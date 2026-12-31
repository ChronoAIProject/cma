//! Task recency evidence for transient hierarchy reads, independent of resource maintenance.
use cma_types::AgentId;
use serde::Deserialize;

use crate::agent_log_event::{AgentLogEvent, AgentLogRecord};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("task_activity_spec.rs");

pub const TASK_ACTIVITY_TYPES: &[&str] = &[
    "owner_message",
    "agent_message",
    "turn_started",
    "turn_completed",
    "turn_failed",
    "turn_interrupted",
    "approval_requested",
    "approval_resolved",
    "tool_call_started",
    "tool_call_updated",
    "tool_output_reported",
];

#[derive(Debug, Deserialize)]
pub struct TaskActivityEvidence {
    pub agent_id: AgentId,
    pub seq: u64,
    pub appended_at: String,
    pub kind: TaskActivityKind,
}

#[derive(Debug, Deserialize)]
pub struct TaskActivityKind {
    #[serde(rename = "type")]
    pub event_type: String,
    pub turn_sequence: Option<u64>,
}

/// The Agent whose committed history is read.
pub trait TaskActivityOwner {
    fn agent_id(&self) -> &AgentId;
    fn last_sequence(&self) -> u64;
}

impl TaskActivityEvidence {
    // formal: core — Copy the entry's position and time under its recorded type. | task_activity::recorded_task_event
    pub fn from_entry<E: AgentLogRecord>(entry: &E) -> Option<Self> {
        let (event_type, turn_sequence) = recorded_task_event(entry.event())?;
        Some(Self {
            agent_id: entry.agent_id().clone(),
            seq: entry.sequence(),
            appended_at: entry.appended_at().to_owned(),
            kind: TaskActivityKind {
                event_type: event_type.to_owned(),
                turn_sequence,
            },
        })
    }

    // formal: core — Compare the identities and parse the time, then apply the committed range. | task_activity::task_evidence_valid
    pub fn valid_for<A: TaskActivityOwner>(&self, agent: &A) -> bool {
        task_evidence_valid(
            &self.agent_id == agent.agent_id(),
            self.seq,
            agent.last_sequence(),
            time::OffsetDateTime::parse(
                &self.appended_at,
                &time::format_description::well_known::Rfc3339,
            )
            .is_ok(),
        )
    }

    // formal: core — Collect the validity, meaning and position that the activity rule compares. | task_activity::task_evidence_valid
    fn facts<A: TaskActivityOwner>(&self, agent: &A) -> TaskActivityFacts {
        TaskActivityFacts {
            valid: self.valid_for(agent),
            event: task_activity_event(&self.kind.event_type),
            sequence: self.seq,
            turn_sequence: self.kind.turn_sequence,
        }
    }

    // formal: core — Publish the activity's own time when its evidence is complete. | task_activity::task_activity_counts
    pub fn timestamp<A: TaskActivityOwner>(
        &self,
        agent: &A,
        start: Option<&Self>,
        gap: Option<&Self>,
    ) -> Option<&str> {
        task_activity_counts(
            self.facts(agent),
            start.map(|start| start.facts(agent)),
            gap.map(|gap| gap.facts(agent)),
        )
        .then_some(self.appended_at.as_str())
    }
}

// formal: core — Select the newest committed activity, gap and turn start, then apply the activity rule. | task_activity::task_activity_counts
pub fn from_log<A: TaskActivityOwner, E: AgentLogRecord>(
    agent: &A,
    entries: &[E],
) -> Option<String> {
    let newest = |selects: fn(TaskActivityEvent) -> bool| {
        entries
            .iter()
            .filter(|entry| entry.sequence() <= agent.last_sequence())
            .filter_map(TaskActivityEvidence::from_entry)
            .filter(|entry| selects(task_activity_event(&entry.kind.event_type)))
            .max_by_key(|entry| entry.seq)
    };
    let latest = newest(is_task_activity)?;
    let gap = newest(|event| matches!(event, TaskActivityEvent::Gap));
    let start = newest(|event| matches!(event, TaskActivityEvent::TurnStarted));
    latest
        .timestamp(agent, start.as_ref(), gap.as_ref())
        .map(str::to_owned)
}

// Rule — Name each task event by its recorded type and keep the turn of a turn boundary. A stop, a deletion and any other entry is not a task event.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures recorded_task_event_rule(event, recorded)))]
pub fn recorded_task_event(event: AgentLogEvent<'_>) -> Option<(&'static str, Option<u64>)> {
    match event {
        AgentLogEvent::OwnerMessage => Some(("owner_message", None)),
        AgentLogEvent::AgentMessage => Some(("agent_message", None)),
        AgentLogEvent::TurnStarted { turn_sequence } => Some(("turn_started", Some(turn_sequence))),
        AgentLogEvent::TurnCompleted { turn_sequence } => {
            Some(("turn_completed", Some(turn_sequence)))
        }
        AgentLogEvent::TurnFailed { turn_sequence } => Some(("turn_failed", Some(turn_sequence))),
        AgentLogEvent::TurnInterrupted { turn_sequence } => {
            Some(("turn_interrupted", Some(turn_sequence)))
        }
        AgentLogEvent::ApprovalRequested { .. } => Some(("approval_requested", None)),
        AgentLogEvent::ApprovalResolved { .. } => Some(("approval_resolved", None)),
        AgentLogEvent::ToolCallStarted => Some(("tool_call_started", None)),
        AgentLogEvent::ToolCallUpdated => Some(("tool_call_updated", None)),
        AgentLogEvent::ToolOutputReported => Some(("tool_output_reported", None)),
        AgentLogEvent::ConversationGap => Some(("conversation_gap", None)),
        AgentLogEvent::Stopped | AgentLogEvent::Deleted | AgentLogEvent::Other => None,
    }
}

/// What a recorded entry type means for task activity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskActivityEvent {
    TurnStarted,
    TurnFinished,
    Step,
    Gap,
    Unlisted,
}

// Rule — Classify the exact recorded type. An unknown type is never activity.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures task_activity_event_rule(event_type, event)))]
pub fn task_activity_event(event_type: &str) -> TaskActivityEvent {
    if event_type == "turn_started" {
        TaskActivityEvent::TurnStarted
    } else if event_type == "turn_completed"
        || event_type == "turn_failed"
        || event_type == "turn_interrupted"
    {
        TaskActivityEvent::TurnFinished
    } else if event_type == "owner_message"
        || event_type == "agent_message"
        || event_type == "approval_requested"
        || event_type == "approval_resolved"
        || event_type == "tool_call_started"
        || event_type == "tool_call_updated"
        || event_type == "tool_output_reported"
    {
        TaskActivityEvent::Step
    } else if event_type == "conversation_gap" {
        TaskActivityEvent::Gap
    } else {
        TaskActivityEvent::Unlisted
    }
}

// Rule — A turn's start, its end and each step in it are activity. A gap or an unknown entry is not.
#[cfg_attr(verus_keep_ghost, verus_spec(activity => ensures is_task_activity_rule(event, activity)))]
pub fn is_task_activity(event: TaskActivityEvent) -> bool {
    match event {
        TaskActivityEvent::TurnStarted
        | TaskActivityEvent::TurnFinished
        | TaskActivityEvent::Step => true,
        TaskActivityEvent::Gap | TaskActivityEvent::Unlisted => false,
    }
}

// Rule — Evidence counts only for its own Agent, with a readable time and a positive sequence inside the committed history.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures task_evidence_valid_rule(same_agent, sequence, last_sequence, readable_time, valid)))]
pub fn task_evidence_valid(
    same_agent: bool,
    sequence: u64,
    last_sequence: u64,
    readable_time: bool,
) -> bool {
    same_agent && 0 < sequence && sequence <= last_sequence && readable_time
}

/// The compared facts of one piece of evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskActivityFacts {
    pub valid: bool,
    pub event: TaskActivityEvent,
    pub sequence: u64,
    pub turn_sequence: Option<u64>,
}

// Rule — Publish activity only from complete evidence. A turn start names its own sequence, a turn end needs the matching earlier start, and no gap may follow the point where that evidence begins.
#[cfg_attr(verus_keep_ghost, verus_spec(counts => ensures task_activity_counts_rule(latest, start, gap, counts)))]
pub fn task_activity_counts(
    latest: TaskActivityFacts,
    start: Option<TaskActivityFacts>,
    gap: Option<TaskActivityFacts>,
) -> bool {
    if !latest.valid {
        return false;
    }
    let since = match latest.event {
        TaskActivityEvent::Step => latest.sequence,
        TaskActivityEvent::TurnStarted => match latest.turn_sequence {
            Some(turn) if turn == latest.sequence => turn,
            _ => return false,
        },
        TaskActivityEvent::TurnFinished => match (start, latest.turn_sequence) {
            (Some(start), Some(turn))
                if start.valid
                    && matches!(start.event, TaskActivityEvent::TurnStarted)
                    && matches!(start.turn_sequence, Some(own) if own == start.sequence)
                    && turn == start.sequence
                    && start.sequence < latest.sequence =>
            {
                start.sequence
            }
            _ => return false,
        },
        TaskActivityEvent::Gap | TaskActivityEvent::Unlisted => return false,
    };
    match gap {
        None => true,
        Some(gap) => {
            gap.valid && matches!(gap.event, TaskActivityEvent::Gap) && gap.sequence < since
        }
    }
}
