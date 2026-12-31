use cma_conversation_domain::agent_output_index::{
    AgentOutputChange, AgentOutputEvent, AgentOutputTotals, AgentTextOutputTotals, AgentToolOutputState,
};
use cma_conversation_domain::output_change_rules::{output_call, output_change_valid, recorded_tool_valid, tool_change_valid};
use vstd::prelude::*;

verus! {

fn tool(start: u64, output: Option<u64>, terminal: Option<u64>) -> (tool: AgentToolOutputState)
    ensures tool.turn_sequence == 2, tool.item_ordinal == 0, tool.start_sequence == start,
        tool.output_sequence == output, tool.terminal_sequence == terminal,
{
    AgentToolOutputState { call_id: String::new(), turn_sequence: 2, item_ordinal: 0, start_sequence: start,
        output_sequence: output, terminal_sequence: terminal }
}

fn totals(items: u64, starts: u64, finishes: u64) -> (totals: AgentOutputTotals)
    ensures totals == (AgentOutputTotals { items, messages: 0, nonempty_messages: 0, tool_starts: starts, tool_finishes: finishes,
        text: AgentTextOutputTotals { deltas: 0, finished: 0, open_bytes: 0 } }),
{
    AgentOutputTotals { items, messages: 0, nonempty_messages: 0, tool_starts: starts, tool_finishes: finishes,
        text: AgentTextOutputTotals { deltas: 0, finished: 0, open_bytes: 0 } }
}

pub fn check_output_call(name: &str, status: &str) {
    let started = output_call(AgentOutputEvent::ToolStarted { call_id: name, status });
    let updated = output_call(AgentOutputEvent::ToolUpdated { call_id: name, status, output: false });
    let output = output_call(AgentOutputEvent::ToolOutput { call_id: name });
    let message = output_call(AgentOutputEvent::Message { bytes: 4 });
    assert(started is Some && started->0@ == name@ && updated is Some && updated->0@ == name@ && output is Some && output->0@ == name@ && message is None); // checks output_call_rule with output_change_rules_client::check_output_call in output_change_rules::only_the_three_tool_events_name_a_call
}

pub fn check_recorded_tool() {
    let whole = recorded_tool_valid(&tool(3, Some(4), Some(5)), 5);
    let early = recorded_tool_valid(&tool(2, None, None), 5);
    let late = recorded_tool_valid(&tool(3, Some(4), Some(6)), 5);
    let output = recorded_tool_valid(&tool(3, Some(3), None), 5);
    assert(whole && !early && !late && !output); // checks recorded_tool_rule with output_change_rules_client::check_recorded_tool in output_change_rules::a_recorded_tool_stays_inside_its_turn_and_source
}

pub fn check_tool_change() {
    let starts = AgentOutputChange { turn_sequence: 2, ordinal: 0, source_sequence: 3, before: totals(0, 0, 0),
        after: totals(1, 1, 0), item_ordinal: 0, message_ordinal: None, tool: None };
    let started = tool_change_valid(&starts, &tool(3, None, None));
    let uncounted = tool_change_valid(&starts, &tool(3, None, Some(3)));
    let unrelated = tool_change_valid(&starts, &tool(4, None, None));
    assert(started && !uncounted && !unrelated); // checks tool_change_rule with output_change_rules_client::check_tool_change in output_change_rules::a_tool_change_counts_exactly_what_its_row_did
}

pub fn check_output_change() {
    let finish = AgentOutputChange { turn_sequence: 2, ordinal: 1, source_sequence: 5, before: totals(1, 1, 0),
        after: totals(1, 1, 1), item_ordinal: 0, message_ordinal: None, tool: Some(tool(3, Some(4), Some(5))) };
    let finished = output_change_valid(&finish);
    let both = output_change_valid(&AgentOutputChange { message_ordinal: Some(0), tool: Some(tool(3, Some(4), Some(5))), ..finish });
    let neither = output_change_valid(&AgentOutputChange { turn_sequence: 2, ordinal: 1, source_sequence: 5,
        before: totals(1, 1, 0), after: totals(1, 1, 1), item_ordinal: 0, message_ordinal: None, tool: None });
    let early = output_change_valid(&AgentOutputChange { turn_sequence: 2, ordinal: 0, source_sequence: 5,
        before: totals(1, 1, 0), after: totals(1, 1, 1), item_ordinal: 0, message_ordinal: None,
        tool: Some(tool(3, Some(4), Some(5))) });
    assert(finished && !both && !neither && !early); // checks output_change_rule with output_change_rules_client::check_output_change in output_change_rules::a_change_is_one_message_or_one_tool_step_at_its_position
}

}
