use cma_types::{AgentId, SubjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{SuggestionStatus, SuggestionWork, STRATEGY_VERSION};
use crate::agent_log_event::{AgentLogEvent, AgentLogRecord};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("context_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CONTEXT_EVENTS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionContext {
    pub goal: String,
    pub answer: String,
    pub confirmed_resources: Vec<String>,
}

/// The turn and answer that suggestions follow.
pub trait AnswerScope: Copy + Serialize {
    fn of(turn_sequence: u64, answer_sequence: u64) -> Self;
    fn turn_sequence(&self) -> u64;
}

/// A committed log entry with the message text that a suggestion quotes.
pub trait SuggestionRecord: AgentLogRecord {
    /// The text of an owner or Agent message, and nothing for any other entry.
    fn text(&self) -> &str;
    fn opens_conversation(&self) -> bool;
}

/// Pending work is identified by its owner, Agent, answer and strategy.
// formal: core — Join the owner's messages and keep the turn's last message, then apply the size and content rule. | suggestions::context::suggestion_answer_admitted
pub fn work_from_turn<Scope: AnswerScope, E: SuggestionRecord>(
    owner: &SubjectId,
    agent_id: &AgentId,
    same_owner: bool,
    entries: &[E],
    authority: String,
    created_at_ms: u64,
) -> Option<SuggestionWork<Scope>> {
    let (first, last) = (entries.first()?, entries.last()?);
    let turn_sequence = suggestion_turn_bounds(
        same_owner,
        entries.len(),
        first.sequence(),
        first.event(),
        last.event(),
    )?;
    let mut goal = String::new();
    let mut latest = None;
    for (offset, entry) in entries.iter().enumerate() {
        let from_agent = match suggestion_turn_row(
            turn_sequence,
            offset,
            entry.agent_id() == agent_id,
            entry.sequence(),
            entry.event(),
        ) {
            SuggestionRow::Refused => return None,
            SuggestionRow::Skipped => continue,
            SuggestionRow::Owner => false,
            SuggestionRow::Agent => true,
        };
        if !from_agent {
            if !goal.is_empty() {
                goal.push('\n');
            }
            goal.push_str(entry.text());
        }
        latest = Some((entry.sequence(), from_agent, entry.text()));
    }
    let (answer_sequence, from_agent, answer) = latest?;
    if !suggestion_answer_admitted(
        goal.trim().is_empty(),
        goal.len(),
        from_agent,
        answer.trim().is_empty(),
        answer.len(),
    ) {
        return None;
    }
    let scope = Scope::of(turn_sequence, answer_sequence);
    let identity = serde_json::to_vec(&(owner, agent_id, scope, STRATEGY_VERSION)).ok()?;
    Some(SuggestionWork {
        id: format!("suggestion:{:x}", Sha256::digest(identity)),
        owner: owner.clone(),
        agent_id: agent_id.clone(),
        scope,
        completed_sequence: last.sequence(),
        strategy_version: STRATEGY_VERSION.into(),
        authority,
        status: SuggestionStatus::Pending,
        context: SuggestionContext {
            goal,
            answer: answer.to_owned(),
            confirmed_resources: Vec::new(),
        },
        set: None,
        created_at_ms,
        started_at_ms: None,
        deadline_ms: None,
        observation: None,
    })
}

impl<Scope: AnswerScope> SuggestionWork<Scope> {
    // formal: core — Compare the stored identities and check each later row, then apply the currency rule. | suggestions::context::suggestion_work_current
    pub fn is_current<E: SuggestionRecord>(
        &self,
        agent_id: &AgentId,
        owner: &SubjectId,
        authority: &str,
        agent: AgentStanding,
        tail: &[E],
        newer_admission: bool,
    ) -> bool {
        let mut quiet = true;
        for (offset, entry) in tail.iter().enumerate() {
            quiet = quiet
                && suggestion_tail_row(
                    self.completed_sequence,
                    offset,
                    &self.agent_id == entry.agent_id(),
                    entry.sequence(),
                    entry.event(),
                    entry.opens_conversation(),
                );
        }
        suggestion_work_current(
            self.scope.turn_sequence(),
            self.completed_sequence,
            agent,
            SuggestionCurrency {
                same_agent: &self.agent_id == agent_id,
                same_owner: &self.owner == owner,
                same_authority: self.authority == authority,
                newer_admission,
                later_rows: tail.len(),
                quiet,
            },
        )
    }
}

// Rule — A suggestion source is at most 128 entries of the owner's Agent, from the start of a turn to the completion of that same turn.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures suggestion_turn_bounds_rule(same_owner, count, first_sequence, first, last, turn)))]
pub fn suggestion_turn_bounds(
    same_owner: bool,
    count: usize,
    first_sequence: u64,
    first: AgentLogEvent<'_>,
    last: AgentLogEvent<'_>,
) -> Option<u64> {
    if !same_owner || count > MAX_CONTEXT_EVENTS {
        return None;
    }
    match (first, last) {
        (
            AgentLogEvent::TurnStarted { turn_sequence },
            AgentLogEvent::TurnCompleted {
                turn_sequence: completed,
            },
        ) if turn_sequence == first_sequence && completed == turn_sequence => Some(turn_sequence),
        _ => None,
    }
}

/// How one row of a completed turn counts for its suggestions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionRow {
    Refused,
    Skipped,
    Owner,
    Agent,
}

// Rule — Every row must be the Agent's next row. A gap, a failure or a second turn start refuses the turn, and only messages carry text.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures suggestion_turn_row_rule(turn_sequence, offset, same_agent, sequence, event, row)))]
pub fn suggestion_turn_row(
    turn_sequence: u64,
    offset: usize,
    same_agent: bool,
    sequence: u64,
    event: AgentLogEvent<'_>,
) -> SuggestionRow {
    if !same_agent || sequence < turn_sequence || sequence - turn_sequence != offset as u64 {
        return SuggestionRow::Refused;
    }
    match event {
        AgentLogEvent::OwnerMessage => SuggestionRow::Owner,
        AgentLogEvent::AgentMessage => SuggestionRow::Agent,
        AgentLogEvent::ConversationGap | AgentLogEvent::TurnFailed { .. } => SuggestionRow::Refused,
        AgentLogEvent::TurnStarted { .. } if offset != 0 => SuggestionRow::Refused,
        _ => SuggestionRow::Skipped,
    }
}

// Rule — Suggest only after a nonblank Agent answer of at most 8192 bytes that ends the turn's messages, for a nonblank goal of at most 4096 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures suggestion_answer_admitted_rule(goal_blank, goal_bytes, from_agent, answer_blank, answer_bytes, admitted)))]
pub fn suggestion_answer_admitted(
    goal_blank: bool,
    goal_bytes: usize,
    from_agent: bool,
    answer_blank: bool,
    answer_bytes: usize,
) -> bool {
    from_agent && !answer_blank && !goal_blank && goal_bytes <= 4096 && answer_bytes <= 8192
}

// Rule — After the completed turn, only the Agent's next rows that start no turn, carry no owner message, lose no output and open no conversation keep the answer current.
#[cfg_attr(verus_keep_ghost, verus_spec(quiet => ensures suggestion_tail_row_rule(completed_sequence, offset, same_agent, sequence, event, opens_conversation, quiet)))]
pub fn suggestion_tail_row(
    completed_sequence: u64,
    offset: usize,
    same_agent: bool,
    sequence: u64,
    event: AgentLogEvent<'_>,
    opens_conversation: bool,
) -> bool {
    same_agent
        && !opens_conversation
        && sequence > completed_sequence
        && sequence - completed_sequence - 1 == offset as u64
        && !matches!(
            event,
            AgentLogEvent::TurnStarted { .. }
                | AgentLogEvent::OwnerMessage
                | AgentLogEvent::ConversationGap
        )
}

/// The latest operation of the Agent, compared with its present runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestOperation {
    pub observed: bool,
    pub same_generation: bool,
    pub turn_sequence: u64,
    pub sequence: u64,
}

/// The present state of the Agent and its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentStanding {
    pub in_sandbox: bool,
    pub ready: bool,
    pub sandbox_accepts_work: bool,
    pub turn_active: bool,
    pub operation: Option<LatestOperation>,
    pub queue_delivered: bool,
    pub last_sequence: u64,
}

/// The stored work compared with the Agent and the rows after its answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestionCurrency {
    pub same_agent: bool,
    pub same_owner: bool,
    pub same_authority: bool,
    pub newer_admission: bool,
    pub later_rows: usize,
    pub quiet: bool,
}

// Rule — Work stays current while the same Agent, owner and authority are idle and ready, its last operation is the observed one of this answer, and the complete later history is short and quiet.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures suggestion_work_current_rule(turn_sequence, completed_sequence, agent, work, current)))]
pub fn suggestion_work_current(
    turn_sequence: u64,
    completed_sequence: u64,
    agent: AgentStanding,
    work: SuggestionCurrency,
) -> bool {
    let settled = match agent.operation {
        None => true,
        Some(operation) => {
            operation.observed
                && operation.same_generation
                && operation.turn_sequence == turn_sequence
                && operation.sequence < completed_sequence
        }
    };
    let idle = agent.ready && !agent.turn_active && agent.queue_delivered && settled;
    let placed = agent.in_sandbox && agent.sandbox_accepts_work;
    let complete = agent.last_sequence >= completed_sequence
        && agent.last_sequence - completed_sequence == work.later_rows as u64
        && work.later_rows <= MAX_CONTEXT_EVENTS;
    work.same_agent
        && work.same_owner
        && work.same_authority
        && !work.newer_admission
        && work.quiet
        && idle
        && placed
        && complete
}
