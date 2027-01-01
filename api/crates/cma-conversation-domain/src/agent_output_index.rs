//! Protocol-neutral output ordering facts. Text and tool payloads remain in the
//! immutable source; tool state is supplied by the caller's indexed snapshot.
use cma_types::AgentId;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_output_index_spec.rs");

/// The byte ceiling of one durable assistant message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DURABLE_AGENT_MESSAGE_BYTES: usize = 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX: u64 = 9_007_199_254_740_991;

/// One committed log entry, read for the output that it records.
pub trait AgentOutputRecord {
    fn agent_id(&self) -> &AgentId;
    fn sequence(&self) -> u64;
    fn output(&self) -> AgentOutputEvent<'_>;
}

#[cfg(not(verus_keep_ghost))]
impl AgentOutputRecord for cma_sandbox_domain::agent_log_records::AgentLogEntry {
    // formal: no decision — Borrow the Agent identity of this retained row.
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    // formal: no decision — Read the sequence of this retained row.
    fn sequence(&self) -> u64 {
        self.seq
    }

    // formal: open — Prove the exact projection from each retained log kind to output facts.
    fn output(&self) -> AgentOutputEvent<'_> {
        use cma_sandbox_domain::agent_log_records::AgentLogKind;

        match &self.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => AgentOutputEvent::TurnStarted {
                turn_sequence: *turn_sequence,
            },
            AgentLogKind::AgentMessageDelta { offset, content } => AgentOutputEvent::Text {
                offset: *offset,
                bytes: content.len(),
            },
            AgentLogKind::AgentMessage { content } => AgentOutputEvent::Message {
                bytes: content.len(),
            },
            AgentLogKind::ToolCallStarted {
                call_id, status, ..
            } => AgentOutputEvent::ToolStarted { call_id, status },
            AgentLogKind::ToolCallUpdated {
                call_id,
                status,
                output,
                ..
            } => AgentOutputEvent::ToolUpdated {
                call_id,
                status,
                output: output.is_some(),
            },
            AgentLogKind::ToolOutputReported { call_id, .. } => {
                AgentOutputEvent::ToolOutput { call_id }
            }
            _ => AgentOutputEvent::Other,
        }
    }
}

#[cfg(not(verus_keep_ghost))]
// formal: core — Project the exact tool call reference on the recorded output row. | output_change_rules::output_call
pub fn recorded_output_call(
    entry: &cma_sandbox_domain::agent_log_records::AgentLogEntry,
) -> Option<&str> {
    crate::output_change_rules::output_call(entry.output())
}

/// The output facts of a log entry. Text and tool payloads appear only as sizes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOutputEvent<'a> {
    TurnStarted {
        turn_sequence: u64,
    },
    Text {
        offset: u32,
        bytes: usize,
    },
    Message {
        bytes: usize,
    },
    ToolStarted {
        call_id: &'a str,
        status: &'a str,
    },
    ToolUpdated {
        call_id: &'a str,
        status: &'a str,
        output: bool,
    },
    ToolOutput {
        call_id: &'a str,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentOutputTotals {
    pub items: u64,
    pub messages: u64,
    pub nonempty_messages: u64,
    pub tool_starts: u64,
    pub tool_finishes: u64,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "AgentTextOutputTotals::is_empty")
    )]
    pub text: AgentTextOutputTotals,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentTextOutputTotals {
    pub deltas: u64,
    pub finished: u64,
    pub open_bytes: u32,
}

impl AgentTextOutputTotals {
    // Rule — Text totals are empty when no text was published, finished or left open.
    #[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures text_totals_empty_rule(*self, empty)))]
    pub fn is_empty(&self) -> bool {
        self.deltas == 0 && self.finished == 0 && self.open_bytes == 0
    }

    // Rule — A message stays open while published text waits for its final entry.
    #[cfg_attr(verus_keep_ghost, verus_spec(open => ensures text_open_rule(self, open)))]
    pub fn is_open(self) -> bool {
        self.open_bytes != 0
    }
}

impl AgentOutputTotals {
    // formal: core — Report the refusal of the counter rule in its stored words. | agent_output_index::output_totals_valid
    pub fn validate(&self, through: u64) -> Result<(), String> {
        output_totals_valid(*self, through).map_err(|refusal| refusal.to_string())
    }
}

/// Why output facts cannot extend or describe their source interval.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AgentOutputRefusal {
    #[error("output count overflow")]
    CountOverflow,
    #[error("output counters do not describe a valid source interval")]
    Counters,
    #[error("output index does not cover its turn interval")]
    Interval,
    #[error("output index source is not the next row in this turn")]
    Row,
    #[error("indexed tool state does not match its source interval")]
    ToolState,
    #[error("output tool lookup has no certified presence or absence")]
    ToolLookup,
    #[error("output text suffix is not contiguous")]
    TextOffset,
    #[error("output text suffix exceeds the message bound")]
    TextBound,
    #[error("final message differs from its published extent")]
    MessageExtent,
    #[error("tool item begins before the assistant message closes")]
    OpenMessage,
}

// Rule — Counters describe an interval only when every item is a message, a tool or the open message, no part exceeds its whole, and the open text fits one message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_totals_valid_rule(totals, through, result)))]
pub fn output_totals_valid(
    totals: AgentOutputTotals,
    through: u64,
) -> Result<(), AgentOutputRefusal> {
    if through > MAX || totals.items > through {
        return Err(AgentOutputRefusal::Counters);
    }
    let open = if totals.text.is_open() { 1 } else { 0 };
    let Some(closed_items) = totals.messages.checked_add(totals.tool_starts) else {
        return Err(AgentOutputRefusal::CountOverflow);
    };
    let Some(items) = closed_items.checked_add(open) else {
        return Err(AgentOutputRefusal::CountOverflow);
    };
    if totals.items != items
        || totals.nonempty_messages > totals.messages
        || totals.tool_finishes > totals.tool_starts
        || totals.text.deltas > through
        || totals.text.finished > totals.nonempty_messages
        || totals.text.finished + open > totals.text.deltas
        || totals.text.open_bytes as usize > MAX_DURABLE_AGENT_MESSAGE_BYTES
    {
        return Err(AgentOutputRefusal::Counters);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentToolOutputState {
    pub call_id: String,
    pub turn_sequence: u64,
    pub item_ordinal: u64,
    pub start_sequence: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(deserialize_with = "Option::deserialize"))]
    pub output_sequence: Option<u64>,
    #[cfg_attr(not(verus_keep_ghost), serde(deserialize_with = "Option::deserialize"))]
    pub terminal_sequence: Option<u64>,
}

/// None is reserved for non-tool source rows. Absent requires a successful,
/// same-snapshot indexed absence check; dependency failure is never absence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentOutputTool<'a> {
    None,
    Absent,
    Stored(&'a AgentToolOutputState),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentOutputChange {
    pub turn_sequence: u64,
    pub ordinal: u64,
    pub source_sequence: u64,
    pub before: AgentOutputTotals,
    pub after: AgentOutputTotals,
    pub item_ordinal: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(deserialize_with = "Option::deserialize"))]
    pub message_ordinal: Option<u64>,
    /// Original start and output-at-first-terminal references, if this is a
    /// tool change. Later output updates must not rewrite this immutable row.
    #[cfg_attr(not(verus_keep_ghost), serde(deserialize_with = "Option::deserialize"))]
    pub tool: Option<AgentToolOutputState>,
}

impl AgentOutputChange {
    // Rule — A message change either appends text to the open message or closes exactly one message. It names the item and message that were current before it, and leaves every tool count alone.
    #[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid_message_change_rule(*self, valid)))]
    pub fn valid_message_change(&self) -> bool {
        let before = self.before;
        let after = self.after;
        let open = before.text.is_open();
        let current_item = if open && before.items > 0 {
            before.items - 1
        } else {
            before.items
        };
        if !matches!(self.message_ordinal, Some(ordinal) if ordinal == before.messages)
            || self.item_ordinal != current_item
            || self.tool.is_some()
            || after.tool_starts != before.tool_starts
            || after.tool_finishes != before.tool_finishes
        {
            return false;
        }
        let opened = if open { 0 } else { 1 };
        let closed = if open { 1 } else { 0 };
        if after.items < before.items || after.items - before.items != opened {
            return false;
        }
        if after.text.deltas > before.text.deltas {
            return after.text.deltas - before.text.deltas == 1
                && after.messages == before.messages
                && after.nonempty_messages == before.nonempty_messages
                && after.text.finished == before.text.finished
                && after.text.open_bytes > before.text.open_bytes;
        }
        after.text.deltas == before.text.deltas
            && after.messages > before.messages
            && after.messages - before.messages == 1
            && after.text.finished >= before.text.finished
            && after.text.finished - before.text.finished == closed
            && !after.text.is_open()
            && after.nonempty_messages >= before.nonempty_messages
            && closed <= after.nonempty_messages - before.nonempty_messages
            && after.nonempty_messages - before.nonempty_messages <= 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentTurnOutputIndex {
    pub agent_id: AgentId,
    pub turn_sequence: u64,
    pub through_sequence: u64,
    pub changes: u64,
    pub totals: AgentOutputTotals,
}

pub struct AgentOutputDelta {
    pub change: Option<AgentOutputChange>,
    pub tool: Option<AgentToolOutputState>,
}

impl AgentTurnOutputIndex {
    // formal: core — Begin empty counters at an accepted turn start. | agent_output_index::output_index_starts
    pub fn start<E: AgentOutputRecord>(entry: &E) -> Result<Self, String> {
        if !output_index_starts(entry.sequence(), entry.output()) {
            return Err("output index must begin at an original turn start".into());
        }
        Ok(Self {
            agent_id: entry.agent_id().clone(),
            turn_sequence: entry.sequence(),
            through_sequence: entry.sequence(),
            changes: 0,
            totals: AgentOutputTotals::default(),
        })
    }

    // formal: no decision — Name the counters that the output rules read.
    fn position(&self) -> AgentOutputPosition {
        AgentOutputPosition {
            turn_sequence: self.turn_sequence,
            through_sequence: self.through_sequence,
            changes: self.changes,
            totals: self.totals,
        }
    }

    // formal: core — Report the refusal of the interval rule in its stored words. | agent_output_index::output_index_valid
    pub fn validate(&self) -> Result<(), String> {
        output_index_valid(self.position()).map_err(|refusal| refusal.to_string())
    }

    /// Constant-size state and at most one immutable change + one tool upsert
    /// per source row. The caller publishes these with the source/head/receipt.
    // formal: core — Compare the Agent, then store the accepted step and describe its change. | agent_output_index::observe_output
    pub fn observe<E: AgentOutputRecord>(
        &mut self,
        entry: &E,
        tool: AgentOutputTool<'_>,
    ) -> Result<AgentOutputDelta, String> {
        let row = AgentOutputRow {
            same_agent: entry.agent_id() == &self.agent_id,
            sequence: entry.sequence(),
            event: entry.output(),
        };
        let before = self.position();
        let step = observe_output(before, row, tool).map_err(|refusal| refusal.to_string())?;
        let tool = step.tool.map(|tool| AgentToolOutputState {
            call_id: tool.call_id.to_owned(),
            turn_sequence: before.turn_sequence,
            item_ordinal: step.item_ordinal,
            start_sequence: tool.start_sequence,
            output_sequence: tool.output_sequence,
            terminal_sequence: tool.terminal_sequence,
        });
        let change = step.changed.then(|| AgentOutputChange {
            turn_sequence: before.turn_sequence,
            ordinal: before.changes,
            source_sequence: row.sequence,
            before: before.totals,
            after: step.next.totals,
            item_ordinal: step.item_ordinal,
            message_ordinal: step.message_ordinal,
            tool: tool.clone(),
        });
        self.through_sequence = step.next.through_sequence;
        self.changes = step.next.changes;
        self.totals = step.next.totals;
        Ok(AgentOutputDelta { change, tool })
    }
}

/// The counters of one turn through its latest indexed row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentOutputPosition {
    pub turn_sequence: u64,
    pub through_sequence: u64,
    pub changes: u64,
    pub totals: AgentOutputTotals,
}

/// One source row, compared with the Agent that the index belongs to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentOutputRow<'a> {
    pub same_agent: bool,
    pub sequence: u64,
    pub event: AgentOutputEvent<'a>,
}

/// The tool references that an accepted row leaves behind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentToolOutputStep<'a> {
    pub call_id: &'a str,
    pub start_sequence: u64,
    pub output_sequence: Option<u64>,
    pub terminal_sequence: Option<u64>,
}

/// What one accepted row does to the index.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentOutputStep<'a> {
    pub next: AgentOutputPosition,
    pub changed: bool,
    pub item_ordinal: u64,
    pub message_ordinal: Option<u64>,
    pub tool: Option<AgentToolOutputStep<'a>>,
}

// Rule — An index begins only at a turn start that names its own positive, exactly stored sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(starts => ensures output_index_starts_rule(sequence, event, starts)))]
pub fn output_index_starts(sequence: u64, event: AgentOutputEvent<'_>) -> bool {
    match event {
        AgentOutputEvent::TurnStarted { turn_sequence } => {
            sequence != 0 && sequence <= MAX && turn_sequence == sequence
        }
        _ => false,
    }
}

// Rule — An index covers its turn when its counters are valid and its changes fit between the item count and the rows after the turn start.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_index_valid_rule(position, result)))]
pub fn output_index_valid(position: AgentOutputPosition) -> Result<(), AgentOutputRefusal> {
    let totals = position.totals;
    output_totals_valid(totals, position.through_sequence)?;
    if position.turn_sequence == 0
        || position.turn_sequence > position.through_sequence
        || position.changes > position.through_sequence - position.turn_sequence
        || totals.items > position.changes
        || position.changes > totals.items + totals.tool_finishes + totals.text.deltas
    {
        return Err(AgentOutputRefusal::Interval);
    }
    Ok(())
}

// Rule — The next row belongs to the same Agent, follows the indexed rows without a gap, and does not start another turn.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_output_row_rule(through, row, next)))]
pub fn next_output_row(through: u64, row: AgentOutputRow<'_>) -> bool {
    row.same_agent
        && row.sequence <= MAX
        && through < row.sequence
        && row.sequence - through == 1
        && !matches!(row.event, AgentOutputEvent::TurnStarted { .. })
}

// Rule — A stored tool matches when it is the named call of this turn, is one of its counted items, and all of its references lie inside the indexed rows after the turn start.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_tool_matches_rule(position, call_id, *tool, matches)))]
pub fn stored_tool_matches(
    position: AgentOutputPosition,
    call_id: &str,
    tool: &AgentToolOutputState,
) -> bool {
    tool.call_id.as_str() == call_id
        && tool.turn_sequence == position.turn_sequence
        && tool.item_ordinal < position.totals.items
        && tool.start_sequence > position.turn_sequence
        && tool.start_sequence <= position.through_sequence
        && match tool.output_sequence {
            Some(output) => output > tool.start_sequence && output <= position.through_sequence,
            None => true,
        }
        && match tool.terminal_sequence {
            Some(terminal) => {
                terminal >= tool.start_sequence && terminal <= position.through_sequence
            }
            None => true,
        }
}

// Rule — A tool call finishes only when it completed or failed.
#[cfg_attr(verus_keep_ghost, verus_spec(finished => ensures terminal_rule(status, finished)))]
pub fn terminal(status: &str) -> bool {
    status == "completed" || status == "failed"
}

// Rule — Accept one next row with a certified tool lookup, count exactly what it adds, and keep a tool's first terminal reference. A refused row changes nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_output_rule(position, row, tool, result)))]
pub fn observe_output<'a>(
    position: AgentOutputPosition,
    row: AgentOutputRow<'a>,
    tool: AgentOutputTool<'_>,
) -> Result<AgentOutputStep<'a>, AgentOutputRefusal> {
    output_index_valid(position)?;
    if !next_output_row(position.through_sequence, row) {
        return Err(AgentOutputRefusal::Row);
    }
    let named = match row.event {
        AgentOutputEvent::ToolStarted { call_id, .. }
        | AgentOutputEvent::ToolUpdated { call_id, .. }
        | AgentOutputEvent::ToolOutput { call_id } => Some(call_id),
        _ => None,
    };
    let previous = match (named, tool) {
        (None, AgentOutputTool::None) | (Some(_), AgentOutputTool::Absent) => None,
        (Some(call_id), AgentOutputTool::Stored(tool)) => {
            if !stored_tool_matches(position, call_id, tool) {
                return Err(AgentOutputRefusal::ToolState);
            }
            Some(tool)
        }
        _ => return Err(AgentOutputRefusal::ToolLookup),
    };
    let before = position.totals;
    let open = before.text.is_open();
    let mut totals = before;
    let mut changed = false;
    let mut item_ordinal = before.items;
    let mut message_ordinal = None;
    let mut updated = None;
    match (row.event, previous) {
        (AgentOutputEvent::Text { offset, bytes }, _) => {
            if bytes == 0 || offset != before.text.open_bytes {
                return Err(AgentOutputRefusal::TextOffset);
            }
            if bytes > MAX_DURABLE_AGENT_MESSAGE_BYTES {
                return Err(AgentOutputRefusal::TextBound);
            }
            changed = true;
            message_ordinal = Some(before.messages);
            totals.text.deltas += 1;
            totals.text.open_bytes += bytes as u32;
            if open {
                item_ordinal -= 1;
            } else {
                totals.items += 1;
            }
        }
        (AgentOutputEvent::Message { bytes }, _) => {
            if open {
                if bytes != before.text.open_bytes as usize {
                    return Err(AgentOutputRefusal::MessageExtent);
                }
                item_ordinal -= 1;
                totals.text.open_bytes = 0;
                totals.text.finished += 1;
            } else {
                totals.items += 1;
            }
            changed = true;
            message_ordinal = Some(before.messages);
            totals.messages += 1;
            if bytes > 0 {
                totals.nonempty_messages += 1;
            }
        }
        (AgentOutputEvent::ToolStarted { call_id, status }, None) => {
            if open {
                return Err(AgentOutputRefusal::OpenMessage);
            }
            changed = true;
            totals.items += 1;
            totals.tool_starts += 1;
            let mut terminal_sequence = None;
            if terminal(status) {
                totals.tool_finishes += 1;
                terminal_sequence = Some(row.sequence);
            }
            updated = Some(AgentToolOutputStep {
                call_id,
                start_sequence: row.sequence,
                output_sequence: None,
                terminal_sequence,
            });
        }
        (
            AgentOutputEvent::ToolUpdated {
                call_id,
                status,
                output,
            },
            Some(tool),
        ) => {
            item_ordinal = tool.item_ordinal;
            let mut terminal_sequence = tool.terminal_sequence;
            if tool.terminal_sequence.is_none() && terminal(status) {
                changed = true;
                totals.tool_finishes += 1;
                terminal_sequence = Some(row.sequence);
            }
            updated = Some(AgentToolOutputStep {
                call_id,
                start_sequence: tool.start_sequence,
                output_sequence: if output {
                    Some(row.sequence)
                } else {
                    tool.output_sequence
                },
                terminal_sequence,
            });
        }
        (AgentOutputEvent::ToolOutput { call_id }, Some(tool)) => {
            item_ordinal = tool.item_ordinal;
            updated = Some(AgentToolOutputStep {
                call_id,
                start_sequence: tool.start_sequence,
                output_sequence: Some(row.sequence),
                terminal_sequence: tool.terminal_sequence,
            });
        }
        _ => {}
    }
    let next = AgentOutputPosition {
        turn_sequence: position.turn_sequence,
        through_sequence: row.sequence,
        changes: if changed {
            position.changes + 1
        } else {
            position.changes
        },
        totals,
    };
    output_index_valid(next)?;
    Ok(AgentOutputStep {
        next,
        changed,
        item_ordinal,
        message_ordinal,
        tool: updated,
    })
}
