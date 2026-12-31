//! Keep the inactivity clock separate from the durable connection audit event.
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentSkillInstallStatus,
    FirstMessageDelivery, SandboxAgentLogActivity,
};
use layer2_core::seconds_from_rfc3339;
use mongodb::bson::{doc, Document};
use serde::{Deserialize, Serialize};

pub mod rules;
use rules::{
    RecoveryActivity, RecoveryAgent, RecoveryClock, RecoveryEntry, RecoveryMessage,
    RecoveryOperation, RecoverySchedule, RecoverySkill, RecoveryWork,
};

const SCHEDULED: &str = "quiet_connection_recovery_schedule_v1";
pub const COMPLETED: &str = "quiet_connection_recovery_activity_v1";

#[derive(Serialize, Deserialize)]
struct Schedule {
    conversation_id: String,
    generation: u64,
    previous_seq: u64,
    fence: u64,
    due_at: String,
}

#[derive(Serialize, Deserialize)]
struct Completion {
    conversation_id: String,
    generation: u64,
    seq: u64,
    appended_at: String,
    activity_at: String,
}

// formal: no decision — Rename each stored skill state to its proof variant in order.
fn skills(agent: &Agent) -> Vec<RecoverySkill> {
    agent
        .work
        .live_skills
        .iter()
        .map(|skill| match skill.status {
            AgentSkillInstallStatus::Pending => RecoverySkill::Pending,
            AgentSkillInstallStatus::Installed => RecoverySkill::Installed,
            AgentSkillInstallStatus::Failed => RecoverySkill::Failed,
        })
        .collect()
}

// formal: no decision — Rename each first-message state to its proof variant.
fn message(state: &FirstMessageDelivery) -> RecoveryMessage {
    match state {
        FirstMessageDelivery::Queued => RecoveryMessage::Queued,
        FirstMessageDelivery::DispatchFenced => RecoveryMessage::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => RecoveryMessage::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => RecoveryMessage::ExecutionObserved,
        FirstMessageDelivery::Completed => RecoveryMessage::Completed,
        FirstMessageDelivery::Failed => RecoveryMessage::Failed,
        FirstMessageDelivery::RecoveryRequired => RecoveryMessage::RecoveryRequired,
    }
}

// formal: no decision — Rename each command state to its proof variant.
fn operation(state: &AgentOperationDelivery) -> RecoveryOperation {
    match state {
        AgentOperationDelivery::DispatchFenced => RecoveryOperation::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed => RecoveryOperation::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved => RecoveryOperation::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed => RecoveryOperation::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired => RecoveryOperation::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost => RecoveryOperation::RuntimeLost,
    }
}

// formal: no decision — Borrow every compared Agent field under its own name.
fn agent_view<'a>(agent: &'a Agent, skills: &'a [RecoverySkill]) -> RecoveryAgent<'a> {
    let conversation = &agent.conversation;
    RecoveryAgent {
        id: agent.id.as_str(),
        status: agent.status,
        lease: agent.operation_lease(),
        work: RecoveryWork {
            stop_requested: agent.requested_stop_reason.is_some(),
            active_turn: conversation.active_turn.is_some(),
            queued_messages: conversation.queued_messages.len(),
            first_message: conversation
                .first_message
                .as_ref()
                .map(|first| message(&first.state)),
            operation: conversation
                .operation
                .as_ref()
                .map(|record| operation(&record.state)),
            skills,
        },
        conversation: conversation.conversation_id.as_deref(),
        generation: conversation.runtime_generation,
        last_seq: conversation.last_seq,
        ready_at: &agent.work.ready_at,
    }
}

// formal: no decision — Borrow the position, time and historical labels of one log entry.
fn entry_view(entry: &AgentLogEntry) -> RecoveryEntry<'_> {
    let (kind, step) = match &entry.kind {
        AgentLogKind::Historical { payload, .. } => {
            (payload["type"].as_str(), payload["step"].as_str())
        }
        _ => (None, None),
    };
    RecoveryEntry {
        agent: entry.agent_id.as_str(),
        seq: entry.seq,
        appended_at: &entry.appended_at,
        appended_seconds: seconds_from_rfc3339(&entry.appended_at),
        kind,
        step,
    }
}

// formal: no decision — Decode the retained clock; a missing or damaged record is absent.
fn stored_clock(row: &Document) -> Option<Completion> {
    mongodb::bson::deserialize_from_bson(row.get(COMPLETED)?.clone()).ok()
}

// formal: no decision — Borrow every compared field of the retained clock.
fn clock_view(clock: &Completion) -> RecoveryClock<'_> {
    RecoveryClock {
        conversation: &clock.conversation_id,
        generation: clock.generation,
        seq: clock.seq,
        appended_at: &clock.appended_at,
        activity_seconds: seconds_from_rfc3339(&clock.activity_at),
    }
}

// formal: core — Recognize only the historical completed connection step. | library type | Borrow the stored labels without changing them. | connection_recovery_activity::rules::connection_completion
pub fn is_connection_completion(entry: &AgentLogEntry) -> bool {
    rules::connection_completion(&entry_view(entry))
}

/// A prior completion carries the clock only while it is still the verified head.
// formal: core — Return the retained activity time only for the exact verified head. | library type | Decode the stored clock once and borrow every compared field. | connection_recovery_activity::rules::clock_matches
pub fn activity_time(row: &Document, agent: &Agent, head: &AgentLogEntry) -> Option<String> {
    let clock = stored_clock(row)?;
    let skills = skills(agent);
    rules::clock_matches(
        &agent_view(agent, &skills),
        &entry_view(head),
        &clock_view(&clock),
    )
    .then_some(clock.activity_at)
}

// formal: core — Publish the retained clock and clear the schedule only for the exact scheduled completion. | library type | Decode the stored schedule and clock once and borrow every compared field. | connection_recovery_activity::rules::completed_publication
pub fn completed_update(
    row: &Document,
    current: &Agent,
    next: &Agent,
    previous: Option<&AgentLogEntry>,
    logs: &[AgentLogEntry],
) -> Result<Option<Document>, SandboxStoreError> {
    let (Some(previous), [entry]) = (previous, logs) else {
        return Ok(None);
    };
    let stored = row
        .get(SCHEDULED)
        .cloned()
        .and_then(|value| mongodb::bson::deserialize_from_bson::<Schedule>(value).ok());
    let clock = stored_clock(row);
    let (current_skills, next_skills) = (skills(current), skills(next));
    let Some((scheduled, activity)) = rules::completed_publication(
        &agent_view(current, &current_skills),
        &agent_view(next, &next_skills),
        stored.as_ref().map(|stored| RecoverySchedule {
            conversation: &stored.conversation_id,
            generation: stored.generation,
            previous_seq: stored.previous_seq,
            fence: stored.fence,
            due_at: &stored.due_at,
        }),
        &entry_view(previous),
        &entry_view(entry),
        clock.as_ref().map(clock_view),
    ) else {
        return Ok(None);
    };
    let activity_at = match (activity, clock) {
        (RecoveryActivity::Carried, Some(clock)) => clock.activity_at,
        _ => previous.appended_at.clone(),
    };
    let proof = Completion {
        conversation_id: scheduled.conversation.to_owned(),
        generation: scheduled.generation,
        seq: entry.seq,
        appended_at: entry.appended_at.clone(),
        activity_at,
    };
    Ok(Some(doc! {
        "$set": { COMPLETED: record_bson(&proof).map_err(SandboxStoreError::Corrupt)? },
        "$unset": { SCHEDULED: "" },
    }))
}

// formal: no decision — Copy the head position and the supplied activity time into the activity record.
pub fn project_head(entry: &AgentLogEntry, activity_at: Option<String>) -> SandboxAgentLogActivity {
    SandboxAgentLogActivity {
        agent_id: entry.agent_id.clone(),
        seq: entry.seq,
        appended_at: entry.appended_at.clone(),
        activity_at,
    }
}
