//! Carry the inactivity clock across a reconnection that did no work.

use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum RecoveryMessage {
    Queued,
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    Completed,
    Failed,
    RecoveryRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum RecoveryOperation {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum RecoverySkill {
    Pending,
    Installed,
    Failed,
}

/// The Agent fields that show work beside the connection itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryWork<'a> {
    pub stop_requested: bool,
    pub active_turn: bool,
    pub queued_messages: usize,
    pub first_message: Option<RecoveryMessage>,
    pub operation: Option<RecoveryOperation>,
    pub skills: &'a [RecoverySkill],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryAgent<'a> {
    pub id: &'a str,
    pub status: AgentStatus,
    pub lease: Option<&'a ActiveOpLease>,
    pub work: RecoveryWork<'a>,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub last_seq: u64,
    pub ready_at: &'a str,
}

/// Where the conversation of one Agent stands.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryPosition<'a> {
    pub id: &'a str,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub last_seq: u64,
}

/// The conversation position stored when a quiet reconnection was admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecoverySchedule<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub previous_seq: u64,
    pub fence: u64,
    pub due_at: &'a str,
}

/// One log entry with its historical type and step labels and its time in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecoveryEntry<'a> {
    pub agent: &'a str,
    pub seq: u64,
    pub appended_at: &'a str,
    pub appended_seconds: Option<u64>,
    pub kind: Option<&'a str>,
    pub step: Option<&'a str>,
}

/// The clock retained by the last quiet completion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecoveryClock<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub seq: u64,
    pub appended_at: &'a str,
    pub activity_seconds: Option<u64>,
}

/// Where the completed reconnection reads the retained activity time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryActivity {
    Carried,
    PreviousEntry,
}

// Rule — A reconnection is quiet only when no stop, turn, message, command or skill still needs work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnection_quiet_rule(work, result)))]
pub fn quiet(work: &RecoveryWork<'_>) -> bool {
    let message = match work.first_message {
        None | Some(RecoveryMessage::Completed | RecoveryMessage::Failed) => true,
        Some(_) => false,
    };
    let operation = !matches!(
        work.operation,
        Some(
            RecoveryOperation::DispatchFenced
                | RecoveryOperation::WriteConfirmed
                | RecoveryOperation::RecoveryRequired
        )
    );
    if work.stop_requested || work.active_turn || work.queued_messages > 0 || !message || !operation
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= work.skills.len(),
            forall |i: int| 0 <= i < index ==> !(#[trigger] work.skills@[i] is Pending),
        decreases work.skills.len() - index
    ))]
    while index < work.skills.len() {
        if matches!(work.skills[index], RecoverySkill::Pending) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — An executing Restart of a quiet Agent keeps its conversation position, write fence and due time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnection_schedule_rule(agent, result)))]
pub fn schedule<'a>(agent: &RecoveryAgent<'a>) -> Option<RecoverySchedule<'a>> {
    let held = agent.lease?.observe();
    if !matches!(agent.status, AgentStatus::Restarting)
        || !matches!(held.kind, MajorOpKind::RestartAgent)
        || !matches!(held.phase, OpExecPhase::Executing)
        || !quiet(&agent.work)
    {
        return None;
    }
    Some(RecoverySchedule {
        conversation: agent.conversation?,
        generation: agent.generation?,
        previous_seq: agent.last_seq,
        fence: held.fence,
        due_at: agent.ready_at,
    })
}

// Rule — Only the historical completed publish_connection step is a connection completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnection_completion_rule(entry, result)))]
pub fn connection_completion(entry: &RecoveryEntry<'_>) -> bool {
    entry.kind == Some("work_step_completed") && entry.step == Some("publish_connection")
}

// Rule — The retained clock belongs to the verified head of this conversation and is not after it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnection_clock_rule(position, head, clock, result)))]
pub fn clock_matches(
    position: &RecoveryPosition<'_>,
    head: &RecoveryEntry<'_>,
    clock: &RecoveryClock<'_>,
) -> bool {
    let ordered = match (clock.activity_seconds, head.appended_seconds) {
        (Some(activity), Some(appended)) => activity <= appended,
        _ => false,
    };
    ordered
        && connection_completion(head)
        && head.agent == position.id
        && head.seq == position.last_seq
        && clock.seq == head.seq
        && clock.appended_at == head.appended_at
        && position.conversation == Some(clock.conversation)
        && position.generation == Some(clock.generation)
}

// Rule — Compare every field of the stored and the current schedule.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnection_schedule_retained_rule(stored, current, result)))]
pub fn schedule_retained(
    stored: Option<RecoverySchedule<'_>>,
    current: &RecoverySchedule<'_>,
) -> bool {
    match stored {
        Some(stored) => {
            stored.conversation == current.conversation
                && stored.generation == current.generation
                && stored.previous_seq == current.previous_seq
                && stored.fence == current.fence
                && stored.due_at == current.due_at
        }
        None => false,
    }
}

// Rule — Publish the clock only for the one completion that ends the exact scheduled quiet reconnection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnection_publication_rule(current, next, stored, previous, entry, clock, result)))]
pub fn completed_publication<'a>(
    current: &RecoveryAgent<'a>,
    next: &RecoveryAgent<'_>,
    stored: Option<RecoverySchedule<'_>>,
    previous: &RecoveryEntry<'_>,
    entry: &RecoveryEntry<'_>,
    clock: Option<RecoveryClock<'_>>,
) -> Option<(RecoverySchedule<'a>, RecoveryActivity)> {
    let scheduled = schedule(current)?;
    let ordered = match (previous.appended_seconds, entry.appended_seconds) {
        (Some(before), Some(after)) => before <= after,
        _ => false,
    };
    if !schedule_retained(stored, &scheduled)
        || !matches!(next.status, AgentStatus::Ready)
        || next.lease.is_some()
        || !quiet(&next.work)
        || next.conversation != Some(scheduled.conversation)
        || next.generation != Some(scheduled.generation)
        || previous.agent != current.id
        || previous.seq != scheduled.previous_seq
        || entry.seq != next.last_seq
        || !connection_completion(entry)
        || !ordered
    {
        return None;
    }
    let position = RecoveryPosition {
        id: current.id,
        conversation: current.conversation,
        generation: current.generation,
        last_seq: current.last_seq,
    };
    let activity = match clock {
        Some(clock) if clock_matches(&position, previous, &clock) => RecoveryActivity::Carried,
        _ => RecoveryActivity::PreviousEntry,
    };
    Some((scheduled, activity))
}
