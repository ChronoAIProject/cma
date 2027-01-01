//! Bounded evidence for the task status of an Agent, read in the session of the caller.
use crate::{
    agent_commands::records::read as read_command, agent_log_codec::read_entry,
    sandbox_storage::signed, CoreStore,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentTaskStatus,
};
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Document},
    options::{Hint, IndexOptions},
    ClientSession, IndexModel,
};
use std::{collections::HashMap, time::Duration};

pub mod activity;
pub mod batch;
pub mod rules;

use activity::rules::active_start_matches;
use rules::{
    completed_turn, evidence_needed, selected_task_entry, GapRange, LatestEvent, TaskEvent,
};

/// The task status of an Agent with the turn that it was observed at.
pub type Observation = (AgentTaskStatus, Option<u64>);

const INDEX: &str = "agent_log_task_status";
const READ_LIMIT: Duration = Duration::from_secs(10);

/// The index behind every lookup of a task event.
// formal: blocked — Construct the fixed name and ordered index keys. | MongoDB index model | The name and the three keys are fixed. | agent_task_status::the_index_serves_agent_type_and_reverse_sequence
pub fn index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"agent_id": 1, "record.kind.type": 1, "seq": -1})
        .options(IndexOptions::builder().name(INDEX.to_owned()).build())
        .build()
}

/// Read the status of one Agent with up to three single lookups.
// formal: core — Read the last task event, a gap behind a completed turn, and one pending command. | MongoDB driver, log and command decoder | Layer 2 judges the evidence. Also decided by agent_task_status::rules::completed_turn. | agent_task_status::rules::evidence_needed
pub async fn read_with_turn(
    store: &CoreStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Observation, SandboxStoreError> {
    if !evidence_needed(agent.status, false) {
        return Ok((AgentTaskStatus::from_latest(agent, None, None, false), None));
    }
    let latest = last_entry(store, &agent.id, None, session).await?;
    let range = completed_turn(latest.as_ref().map(event), agent.conversation.last_seq);
    let gap = match range {
        Some(range) => last_entry(store, &agent.id, Some(range), session).await?,
        None => None,
    };
    let pending = store
        .command_rows()
        .find_one(doc! {
            "agent_id": agent.id.as_str(), "status": { "$in": ["queued", "in_progress", "waiting_action"] },
        })
        .max_time(READ_LIMIT)
        .session(session)
        .await
        .map_err(unavailable)?;
    if let Some(document) = &pending {
        read_command(document)
            .map_err(|_| SandboxStoreError::Corrupt("task command evidence is invalid".into()))?;
    }
    Ok((
        AgentTaskStatus::from_latest(agent, latest.as_ref(), gap.as_ref(), pending.is_some()),
        AgentTaskStatus::observed_turn(agent, latest.as_ref()),
    ))
}

// formal: blocked — Select every kind of event that changes the task status. | BSON document builder | The Agent is copied beside the fixed kinds. last_entry checks each returned row with selected_task_entry. | agent_task_status::a_ready_agent_is_read_with_up_to_three_lookups
fn latest_filter(agent: &AgentId) -> Document {
    doc! {
        "agent_id": agent.as_str(),
        "record.kind.type": { "$in": ["created", "turn_started", "turn_completed", "turn_failed", "turn_interrupted", "conversation_gap"] },
    }
}

// formal: blocked — Select the gaps strictly inside the range. | BSON document builder and Kit integer conversion | Both ends are stored as Int64. last_entry checks the returned gap with selected_task_entry. | agent_task_status::a_ready_agent_is_read_with_up_to_three_lookups
fn gap_filter(agent: &AgentId, range: GapRange) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "agent_id": agent.as_str(),
        "seq": {
            "$gt": signed(range.after, "turn sequence").map_err(SandboxStoreError::Corrupt)?,
            "$lt": signed(range.before, "completion sequence").map_err(SandboxStoreError::Corrupt)?,
        },
        "record.kind.type": "conversation_gap",
    })
}

// formal: core — Use the latest eligible task row of the requested Agent or the newest gap strictly inside its requested interval. | MongoDB driver and log decoder | The server applies the verified reverse-sequence sort and single-row limit. Check the decoded Agent, event and interval. Also decided by agent_task_status::rules::task_history_order. | agent_task_status::rules::selected_task_entry
async fn last_entry(
    store: &CoreStore,
    agent: &AgentId,
    gap: Option<GapRange>,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    let filter = match gap {
        Some(range) => gap_filter(agent, range)?,
        None => latest_filter(agent),
    };
    let row = store
        .agent_log_rows()
        .find_one(filter)
        .sort(doc! { "seq": rules::task_history_order() })
        .max_time(READ_LIMIT)
        .session(session)
        .await
        .map_err(unavailable)?;
    let Some(entry) = row.as_ref().map(read_entry).transpose()? else {
        return Ok(None);
    };
    let selected = selected_task_entry(
        agent.as_str(),
        entry.agent_id.as_str(),
        entry.seq,
        task_kind(&entry.kind),
        gap,
    );
    Ok(selected.then_some(entry))
}

// formal: blocked — Name each task-evidence event and group the other event kinds. | Layer 2 event variants | selected_task_entry judges the names. | agent_task_status::every_event_maps_to_its_task_tag
fn task_kind(event: &AgentLogKind) -> TaskEvent {
    match event {
        AgentLogKind::Created { .. } => TaskEvent::Created,
        AgentLogKind::TurnStarted { .. } => TaskEvent::Started,
        AgentLogKind::TurnCompleted { .. } => TaskEvent::Completed,
        AgentLogKind::TurnFailed { .. } => TaskEvent::Failed,
        AgentLogKind::TurnInterrupted { .. } => TaskEvent::Interrupted,
        AgentLogKind::ConversationGap { .. } => TaskEvent::Gap,
        _ => TaskEvent::Other,
    }
}

// formal: blocked — Name the completed turn of a log entry. | Layer 2 log event | Every other event has no completed turn. | agent_task_status::every_event_keeps_its_own_turn
fn event(entry: &AgentLogEntry) -> LatestEvent {
    LatestEvent {
        sequence: entry.seq,
        completed: match entry.kind {
            AgentLogKind::TurnCompleted { turn_sequence } => Some(turn_sequence),
            _ => None,
        },
    }
}

// formal: blocked — Name the turn that a log event started. | Layer 2 log event | Every other event starts no turn. | agent_task_status::every_event_keeps_its_own_turn
fn started_turn(kind: &AgentLogKind) -> Option<u64> {
    match kind {
        AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
        _ => None,
    }
}

/// Read when the active turn of each Agent started.
// formal: core — Take the time only from the start of the active turn of the same Agent within its head. | MongoDB driver and log decoder | An Agent without an active turn or without a stored start has no time. | agent_task_status::activity::rules::active_start_matches
pub async fn active_starts(
    store: &CoreStore,
    agents: &[Agent],
    session: &mut ClientSession,
) -> Result<HashMap<AgentId, String>, SandboxStoreError> {
    let mut starts = HashMap::new();
    for agent in agents {
        let Some(turn) = agent.conversation.active_turn else {
            continue;
        };
        let head = agent.conversation.last_seq;
        // The index has equality on Agent and type, then a reverse sequence scan.
        // find_one limits the matching result to one row within the snapshot head.
        let row = store
            .agent_log_rows()
            .find_one(active_start_filter(&agent.id, turn, head)?)
            .sort(doc! { "seq": -1 })
            .hint(Hint::Name(INDEX.into()))
            .max_time(READ_LIMIT)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { continue };
        let entry = read_entry(&row)?;
        if active_start_matches(
            (
                entry.agent_id.as_str(),
                entry.seq,
                started_turn(&entry.kind),
            ),
            (agent.id.as_str(), head, turn),
        ) {
            starts.insert(entry.agent_id, entry.appended_at);
        }
    }
    Ok(starts)
}

// formal: blocked — Select the start of one turn up to the head. | BSON document builder and Kit integer conversion | Both numbers are stored as Int64. The returned row is checked by active_start_matches. See agent_task_status::every_event_keeps_its_own_turn for event-kind cases. | agent_task_status::current_turn_lookup_cannot_cross_agent_or_confirmed_history_boundaries
fn active_start_filter(id: &AgentId, turn: u64, head: u64) -> Result<Document, SandboxStoreError> {
    Ok(
        doc! { "agent_id": id.as_str(), "record.kind.type": "turn_started",
        "record.kind.turn_sequence": signed(turn, "turn sequence").map_err(SandboxStoreError::Corrupt)?,
        "seq": { "$lte": signed(head, "last sequence").map_err(SandboxStoreError::Corrupt)? } },
    )
}

// formal: blocked — Keep the text of the driver error. | MongoDB error text | The driver formats its own error. | agent_task_status::an_unreadable_answer_keeps_its_own_error
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
#[path = "../tests/boundary/agent_log_events.rs"]
mod task_event_fixtures;

#[cfg(test)]
#[test]
fn every_event_maps_to_its_task_tag() {
    task_event_fixtures::assert_names(
        |event| {
            match task_kind(event) {
                TaskEvent::Created => "created",
                TaskEvent::Started => "started",
                TaskEvent::Completed => "completed",
                TaskEvent::Failed => "failed",
                TaskEvent::Interrupted => "interrupted",
                TaskEvent::Gap => "gap",
                TaskEvent::Other => "other",
            }
            .to_owned()
        },
        &[
            ("Created", "created"),
            ("TurnStarted", "started"),
            ("TurnCompleted", "completed"),
            ("TurnFailed", "failed"),
            ("TurnInterrupted", "interrupted"),
            ("ConversationGap", "gap"),
        ],
        "other",
    );
}
