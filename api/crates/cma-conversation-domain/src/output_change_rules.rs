//! Check one stored output change against the counters around it.
use crate::agent_output_index::{
    output_totals_valid, AgentOutputChange, AgentOutputEvent, AgentToolOutputState,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_change_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX: u64 = 9_007_199_254_740_991;

impl AgentOutputChange {
    // formal: core — Check a decoded change before it is stored or returned. | output_change_rules::output_change_valid
    pub fn is_valid(&self) -> bool {
        output_change_valid(self)
    }
}

// Rule — Exactly the three tool events name a call, and the name is returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(call => ensures output_call_rule(event, call)))]
pub fn output_call(event: AgentOutputEvent<'_>) -> Option<&str> {
    match event {
        AgentOutputEvent::ToolStarted { call_id, .. }
        | AgentOutputEvent::ToolUpdated { call_id, .. }
        | AgentOutputEvent::ToolOutput { call_id } => Some(call_id),
        _ => None,
    }
}

// Rule — A stored tool starts after its turn within the source, holds a possible item position, and names its output and terminal rows in order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recorded_tool_rule(*tool, through, valid)))]
pub fn recorded_tool_valid(tool: &AgentToolOutputState, through: u64) -> bool {
    through <= MAX
        && tool.turn_sequence > 0
        && tool.start_sequence > tool.turn_sequence
        && tool.start_sequence <= through
        && tool.item_ordinal < tool.start_sequence - tool.turn_sequence
        && match tool.output_sequence {
            Some(output) => output > tool.start_sequence && output <= through,
            None => true,
        }
        && match tool.terminal_sequence {
            Some(terminal) => terminal >= tool.start_sequence && terminal <= through,
            None => true,
        }
}

// Rule — A tool change starts or finishes the tool at exactly its source row. It changes only the matching counts, and a tool starts only while no message is open.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_change_rule(*change, *tool, valid)))]
pub fn tool_change_valid(change: &AgentOutputChange, tool: &AgentToolOutputState) -> bool {
    let before = change.before;
    let after = change.after;
    let started = tool.start_sequence == change.source_sequence;
    let finished = match tool.terminal_sequence {
        Some(terminal) => terminal == change.source_sequence,
        None => false,
    };
    if !(started || finished)
        || !recorded_tool_valid(tool, change.source_sequence)
        || tool.turn_sequence != change.turn_sequence
        || tool.item_ordinal != change.item_ordinal
    {
        return false;
    }
    if started {
        if tool.output_sequence.is_some()
            || change.item_ordinal != before.items
            || before.text.is_open()
        {
            return false;
        }
    } else if change.item_ordinal >= before.items {
        return false;
    }
    let starts = if started { 1 } else { 0 };
    let finishes = if finished { 1 } else { 0 };
    after.items >= before.items
        && after.items - before.items == starts
        && after.tool_starts >= before.tool_starts
        && after.tool_starts - before.tool_starts == starts
        && after.tool_finishes >= before.tool_finishes
        && after.tool_finishes - before.tool_finishes == finishes
        && after.messages == before.messages
        && after.nonempty_messages == before.nonempty_messages
        && after.text.deltas == before.text.deltas
        && after.text.finished == before.text.finished
        && after.text.open_bytes == before.text.open_bytes
}

// Rule — An output change lies after its turn start, joins two valid counters, holds a possible position, and is either one message change or one tool change.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures output_change_rule(*change, valid)))]
pub fn output_change_valid(change: &AgentOutputChange) -> bool {
    let before = change.before;
    if change.turn_sequence == 0 || change.source_sequence <= change.turn_sequence {
        return false;
    }
    if output_totals_valid(before, change.source_sequence - 1).is_err()
        || output_totals_valid(change.after, change.source_sequence).is_err()
    {
        return false;
    }
    if change.ordinal >= change.source_sequence - change.turn_sequence
        || change.ordinal < before.items
        || change.ordinal > before.items + before.tool_finishes + before.text.deltas
        || change.item_ordinal >= change.after.items
    {
        return false;
    }
    match (&change.tool, change.message_ordinal) {
        (None, Some(_)) => change.valid_message_change(),
        (Some(tool), None) => tool_change_valid(change, tool),
        _ => false,
    }
}
