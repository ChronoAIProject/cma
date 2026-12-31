//! Agreement of certified output evidence with the captured Agent and its original rows.
use crate::agent_output_index::{
    terminal, AgentOutputEvent, AgentOutputTotals, AgentTextOutputTotals, AgentToolOutputState,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_evidence_spec.rs");

/// The position of one Agent, as its reader or its retained record names it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputHead {
    pub through: u64,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
}

/// The original rows that certify one turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnReferences {
    pub terminal: Option<u64>,
    pub usage: Option<u64>,
    pub prewrite: Option<u64>,
    pub legacy_model_known: bool,
}

/// Why a tool change does not follow from its counters.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IndexedToolChangeError {
    #[error("immutable tool references are ahead of their change")]
    References,
    #[error("invalid tool item ordinal")]
    Item,
    #[error("output change is neither a start nor first terminal")]
    Unrelated,
    #[error("output change counters disagree with its item")]
    Counters,
}

/// Why an original row does not support a tool reference.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ToolPointRefusal {
    #[error("tool start differs from its certified reference")]
    Start,
    #[error("tool point has an incompatible kind")]
    Kind,
    #[error("tool point belongs to another call")]
    Call,
    #[error("tool terminal differs from its certified reference")]
    Terminal,
}

// Rule — A reader describes this capture only when it names the same Agent, head, runtime generation and active turn, and when its facts and its index are both for the requested turn.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures output_capture_rule(same_agent, reader, agent, facts_turn, index_turn, requested, matched),
))]
pub fn matches_output_capture(
    same_agent: bool,
    reader: OutputHead,
    agent: OutputHead,
    facts_turn: Option<u64>,
    index_turn: Option<u64>,
    requested: Option<u64>,
) -> bool {
    same_agent
        && reader.through == agent.through
        && reader.runtime_generation == agent.runtime_generation
        && reader.active_turn == agent.active_turn
        && facts_turn == requested
        && index_turn == requested
}

// Rule — An index supports its turn facts when it belongs to the same Agent, ends no later than the certified head, and both name the same original rows.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures certified_turn_rule(same_agent, index_through, through, reader, facts, matched),
))]
pub fn matches_certified_turn(
    same_agent: bool,
    index_through: u64,
    through: u64,
    reader: TurnReferences,
    facts: TurnReferences,
) -> bool {
    same_agent
        && index_through <= through
        && reader.terminal == facts.terminal
        && reader.usage == facts.usage
        && reader.prewrite == facts.prewrite
        && reader.legacy_model_known == facts.legacy_model_known
}

// Rule — The row that caused a change lies after the turn start and inside the indexed rows.
#[cfg_attr(verus_keep_ghost, verus_spec(inside =>
    ensures output_source_rule(turn, through, source, inside),
))]
pub fn inside_output_turn(turn: u64, through: u64, source: u64) -> bool {
    turn < source && source <= through
}

// Rule — Two neighboring changes agree on the counters between them.
#[cfg_attr(verus_keep_ghost, verus_spec(consecutive =>
    ensures output_counters_rule(after, before, consecutive),
))]
pub fn output_counters_continue(after: AgentOutputTotals, before: AgentOutputTotals) -> bool {
    after.items == before.items
        && after.messages == before.messages
        && after.nonempty_messages == before.nonempty_messages
        && after.tool_starts == before.tool_starts
        && after.tool_finishes == before.tool_finishes
        && after.text.deltas == before.text.deltas
        && after.text.finished == before.text.finished
        && after.text.open_bytes == before.text.open_bytes
}

// Rule — Keep the first tool-evidence refusal and account only for the original start and first terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures indexed_tool_change_result(tool, source, item, before, after, result),
))]
pub fn validate_indexed_change(
    tool: &AgentToolOutputState,
    source: u64,
    item: u64,
    before: &AgentOutputTotals,
    after: &AgentOutputTotals,
) -> Result<(), IndexedToolChangeError> {
    let output_ahead = match tool.output_sequence {
        Some(sequence) => sequence > source,
        None => false,
    };
    let terminal_ahead = match tool.terminal_sequence {
        Some(sequence) => sequence > source,
        None => false,
    };
    if tool.item_ordinal != item || tool.start_sequence > source || output_ahead || terminal_ahead {
        return Err(IndexedToolChangeError::References);
    }
    let (starts, finishes) = if tool.start_sequence == source {
        if item != before.items || before.text.is_open() {
            return Err(IndexedToolChangeError::Item);
        }
        (
            1,
            if tool.terminal_sequence == Some(source) {
                1
            } else {
                0
            },
        )
    } else if tool.terminal_sequence == Some(source) {
        (0, 1)
    } else {
        return Err(IndexedToolChangeError::Unrelated);
    };
    if after.items as u128 != before.items as u128 + starts
        || after.tool_starts as u128 != before.tool_starts as u128 + starts
        || after.tool_finishes as u128 != before.tool_finishes as u128 + finishes
        || after.messages != before.messages
        || after.nonempty_messages != before.nonempty_messages
        || after.text.deltas != before.text.deltas
        || after.text.finished != before.text.finished
        || after.text.open_bytes != before.text.open_bytes
    {
        return Err(IndexedToolChangeError::Counters);
    }
    Ok(())
}

// Rule — The first row starts the named call. Every row belongs to that call, and the certified terminal row is a start or an update that completed or failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures tool_point_rule(first, terminal_row, call_id, event, result),
))]
pub fn tool_point_valid(
    first: bool,
    terminal_row: bool,
    call_id: &str,
    event: AgentOutputEvent<'_>,
) -> Result<(), ToolPointRefusal> {
    let (started, named, status) = match event {
        AgentOutputEvent::ToolStarted { call_id, status } => (true, call_id, Some(status)),
        AgentOutputEvent::ToolUpdated {
            call_id, status, ..
        } => (false, call_id, Some(status)),
        AgentOutputEvent::ToolOutput { call_id } => (false, call_id, None),
        _ => {
            return Err(if first {
                ToolPointRefusal::Start
            } else {
                ToolPointRefusal::Kind
            })
        }
    };
    let same_call = named == call_id;
    if first && !(started && same_call) {
        return Err(ToolPointRefusal::Start);
    }
    if !same_call {
        return Err(ToolPointRefusal::Call);
    }
    let finished = match status {
        Some(status) => terminal(status),
        None => false,
    };
    if terminal_row && !finished {
        return Err(ToolPointRefusal::Terminal);
    }
    Ok(())
}

// Rule — Only the active turn has an open message, and only while its published text waits for the final entry.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures open_message_rule(active_turn, turn, text, open),
))]
pub fn has_open_message(active_turn: Option<u64>, turn: u64, text: AgentTextOutputTotals) -> bool {
    match active_turn {
        Some(active) => active == turn && text.is_open(),
        None => false,
    }
}

// Rule — The held open message has exactly the published number of bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures open_message_extent_rule(text, held, matched),
))]
pub fn matches_open_message(text: AgentTextOutputTotals, held: usize) -> bool {
    held == text.open_bytes as usize
}
