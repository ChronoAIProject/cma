use crate::agent_output_index::{exact, one_if, totals_sound, valid_message_change_rule, AgentOutputTotals};

verus! {

pub open spec fn output_call_rule(event: AgentOutputEvent, call: Option<&str>) -> bool {
    match event {
        AgentOutputEvent::ToolStarted { call_id, .. } => call is Some && call->0@ == call_id@,
        AgentOutputEvent::ToolUpdated { call_id, .. } => call is Some && call->0@ == call_id@,
        AgentOutputEvent::ToolOutput { call_id } => call is Some && call->0@ == call_id@,
        _ => call is None,
    }
}

pub open spec fn recorded_tool_rule(tool: AgentToolOutputState, through: u64, valid: bool) -> bool {
    valid <==> {
        &&& 1 <= tool.turn_sequence < tool.start_sequence <= through && exact(through as int)
        &&& tool.turn_sequence + tool.item_ordinal < tool.start_sequence
        &&& tool.output_sequence matches Some(output) ==> tool.start_sequence < output <= through
        &&& tool.terminal_sequence matches Some(terminal) ==> tool.start_sequence <= terminal <= through
    }
}

/// The counters after a tool started, finished, or did both in one row.
pub open spec fn tool_counted(before: AgentOutputTotals, after: AgentOutputTotals, started: bool, finished: bool) -> bool {
    &&& after.items == before.items + one_if(started)
    &&& after.tool_starts == before.tool_starts + one_if(started)
    &&& after.tool_finishes == before.tool_finishes + one_if(finished)
    &&& after == AgentOutputTotals {
        items: after.items, tool_starts: after.tool_starts, tool_finishes: after.tool_finishes, ..before
    }
}

pub open spec fn tool_change_rule(change: AgentOutputChange, tool: AgentToolOutputState, valid: bool) -> bool {
    let started = tool.start_sequence == change.source_sequence;
    let finished = tool.terminal_sequence == Some(change.source_sequence);
    valid <==> {
        &&& started || finished
        &&& recorded_tool_rule(tool, change.source_sequence, true)
        &&& tool.turn_sequence == change.turn_sequence && tool.item_ordinal == change.item_ordinal
        &&& started ==> tool.output_sequence is None && change.before.text.open_bytes == 0
        &&& if started { change.item_ordinal == change.before.items } else { change.item_ordinal < change.before.items }
        &&& tool_counted(change.before, change.after, started, finished)
    }
}

pub open spec fn output_change_rule(change: AgentOutputChange, valid: bool) -> bool {
    let before = change.before;
    valid <==> {
        &&& 1 <= change.turn_sequence < change.source_sequence
        &&& totals_sound(before, (change.source_sequence - 1) as u64)
        &&& totals_sound(change.after, change.source_sequence)
        &&& before.items <= change.ordinal <= before.items + before.tool_finishes + before.text.deltas
        &&& change.turn_sequence + change.ordinal < change.source_sequence
        &&& change.item_ordinal < change.after.items
        &&& match (change.tool, change.message_ordinal) {
            (Some(tool), None) => tool_change_rule(change, tool, true),
            (None, Some(_)) => valid_message_change_rule(change, true),
            _ => false,
        }
    }
}

}
