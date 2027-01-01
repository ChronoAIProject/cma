use cma_conversation_domain::agent_output_index::{
    next_output_row, observe_output, output_index_starts, output_index_valid, output_totals_valid, stored_tool_matches,
    terminal, AgentOutputChange, AgentOutputEvent, AgentOutputPosition, AgentOutputRefusal, AgentOutputRow,
    AgentOutputTool, AgentOutputTotals, AgentTextOutputTotals, AgentToolOutputState,
};

verus! {

pub fn check_text_totals_empty() {
    let none = AgentTextOutputTotals { deltas: 0, finished: 0, open_bytes: 0 }.is_empty();
    let closed = AgentTextOutputTotals { deltas: 1, finished: 1, open_bytes: 0 }.is_empty();
    assert(none && !closed); // checks text_totals_empty_rule with check_text_totals_empty in agent_output_index::empty_text_totals_stay_out_of_stored_records
}

pub fn check_text_open() {
    let open = AgentTextOutputTotals { deltas: 1, finished: 0, open_bytes: 4 }.is_open();
    let closed = AgentTextOutputTotals { deltas: 1, finished: 1, open_bytes: 0 }.is_open();
    assert(open && !closed); // checks text_open_rule with check_text_open in agent_output_index::text_stays_one_open_message_until_its_final_entry
}

/// One finished message, one finished tool and four open bytes.
pub fn sample_totals(items: u64, messages: u64) -> (totals: AgentOutputTotals)
    ensures totals == (AgentOutputTotals { items, messages, nonempty_messages: 1, tool_starts: 1, tool_finishes: 1,
        text: AgentTextOutputTotals { deltas: 2, finished: 1, open_bytes: 4 } }),
{
    AgentOutputTotals { items, messages, nonempty_messages: 1, tool_starts: 1, tool_finishes: 1,
        text: AgentTextOutputTotals { deltas: 2, finished: 1, open_bytes: 4 } }
}

pub fn check_output_totals_valid() {
    let whole = output_totals_valid(sample_totals(3, 1), 9);
    let uneven = output_totals_valid(sample_totals(4, 1), 9);
    let wide = output_totals_valid(sample_totals(3, u64::MAX), 9);
    assert(whole is Ok && uneven is Err && wide == Err::<(), _>(AgentOutputRefusal::CountOverflow)); // checks output_totals_valid_rule with check_output_totals_valid in agent_output_index::counters_describe_only_their_own_interval
}

pub fn check_output_index_valid() {
    let totals = sample_totals(3, 1);
    let covered = output_index_valid(AgentOutputPosition { turn_sequence: 2, through_sequence: 9, changes: 5, totals });
    let excess = output_index_valid(AgentOutputPosition { turn_sequence: 2, through_sequence: 9, changes: 7, totals });
    let absent = output_index_valid(AgentOutputPosition { turn_sequence: 0, through_sequence: 9, changes: 5, totals });
    assert(covered is Ok && excess is Err && absent is Err); // checks output_index_valid_rule with check_output_index_valid in agent_output_index::changes_fit_between_the_items_and_the_turn_rows
}

pub fn check_valid_message_change() {
    let open = AgentOutputTotals { items: 1, messages: 0, nonempty_messages: 0, tool_starts: 0, tool_finishes: 0,
        text: AgentTextOutputTotals { deltas: 1, finished: 0, open_bytes: 4 } };
    let closed = AgentOutputTotals { items: 1, messages: 1, nonempty_messages: 1, tool_starts: 0, tool_finishes: 0,
        text: AgentTextOutputTotals { deltas: 1, finished: 1, open_bytes: 0 } };
    let empty = AgentOutputTotals { items: 1, messages: 1, nonempty_messages: 0, tool_starts: 0, tool_finishes: 0,
        text: AgentTextOutputTotals { deltas: 1, finished: 1, open_bytes: 0 } };
    let finishes = AgentOutputChange { turn_sequence: 1, ordinal: 1, source_sequence: 3, before: open, after: closed,
        item_ordinal: 0, message_ordinal: Some(0), tool: None }.valid_message_change();
    let loses_text = AgentOutputChange { turn_sequence: 1, ordinal: 1, source_sequence: 3, before: open, after: empty,
        item_ordinal: 0, message_ordinal: Some(0), tool: None }.valid_message_change();
    let next_item = AgentOutputChange { turn_sequence: 1, ordinal: 1, source_sequence: 3, before: open, after: closed,
        item_ordinal: 1, message_ordinal: Some(0), tool: None }.valid_message_change();
    assert(finishes && !loses_text && !next_item); // checks valid_message_change_rule with check_valid_message_change in agent_output_index::a_message_change_extends_or_closes_one_message
}

pub fn check_output_index_starts() {
    let own = output_index_starts(5, AgentOutputEvent::TurnStarted { turn_sequence: 5 });
    let other = output_index_starts(5, AgentOutputEvent::TurnStarted { turn_sequence: 4 });
    let zero = output_index_starts(0, AgentOutputEvent::TurnStarted { turn_sequence: 0 });
    let message = output_index_starts(5, AgentOutputEvent::Message { bytes: 5 });
    assert(own && !other && !zero && !message); // checks output_index_starts_rule with check_output_index_starts in agent_output_index::an_index_begins_at_its_own_turn_start
}

pub fn check_next_output_row() {
    let event = AgentOutputEvent::Other;
    let next = next_output_row(4, AgentOutputRow { same_agent: true, sequence: 5, event });
    let gap = next_output_row(4, AgentOutputRow { same_agent: true, sequence: 6, event });
    let foreign = next_output_row(4, AgentOutputRow { same_agent: false, sequence: 5, event });
    let turn = next_output_row(4, AgentOutputRow { same_agent: true, sequence: 5, event: AgentOutputEvent::TurnStarted { turn_sequence: 5 } });
    assert(next && !gap && !foreign && !turn); // checks next_output_row_rule with check_next_output_row in agent_output_index::only_the_next_row_of_the_same_turn_is_indexed
}

pub fn check_stored_tool_matches(call_id: String) {
    let position = AgentOutputPosition { turn_sequence: 2, through_sequence: 9, changes: 5, totals: sample_totals(3, 1) };
    let mut tool = AgentToolOutputState { call_id, turn_sequence: 2, item_ordinal: 1, start_sequence: 4,
        output_sequence: Some(5), terminal_sequence: Some(4) };
    let own = stored_tool_matches(position, tool.call_id.as_str(), &tool);
    tool.output_sequence = Some(10);
    let later = stored_tool_matches(position, tool.call_id.as_str(), &tool);
    tool.output_sequence = None;
    tool.turn_sequence = 1;
    let foreign = stored_tool_matches(position, tool.call_id.as_str(), &tool);
    assert(own && !later && !foreign); // checks stored_tool_matches_rule with check_stored_tool_matches in agent_output_index::a_stored_tool_belongs_to_the_call_and_the_indexed_rows
}

pub fn check_terminal() {
    let completed = terminal("completed");
    let failed = terminal("failed");
    let running = terminal("in_progress");
    proof {
        reveal_strlit("completed"); reveal_strlit("failed"); reveal_strlit("in_progress");
        assert("in_progress"@[0] == 'i');
    }
    assert(completed && failed && !running); // checks terminal_rule with check_terminal in agent_output_index::a_tool_keeps_its_first_terminal_reference
}

pub fn check_observe_output() {
    let totals = AgentOutputTotals { items: 1, messages: 0, nonempty_messages: 0, tool_starts: 0, tool_finishes: 0,
        text: AgentTextOutputTotals { deltas: 1, finished: 0, open_bytes: 4 } };
    let position = AgentOutputPosition { turn_sequence: 1, through_sequence: 2, changes: 1, totals };
    let finished = observe_output(position, AgentOutputRow { same_agent: true, sequence: 3, event: AgentOutputEvent::Message { bytes: 4 } }, AgentOutputTool::None);
    let differs = observe_output(position, AgentOutputRow { same_agent: true, sequence: 3, event: AgentOutputEvent::Message { bytes: 5 } }, AgentOutputTool::None);
    let uncertified = observe_output(position, AgentOutputRow { same_agent: true, sequence: 3, event: AgentOutputEvent::Message { bytes: 4 } }, AgentOutputTool::Absent);
    let ghost next = finished->Ok_0.next.totals;
    let ghost counted = next.messages == 1 && next.nonempty_messages == 1 && next.items == 1 && next.text.open_bytes == 0;
    assert(finished is Ok && counted && differs is Err && uncertified is Err); // checks observe_output_rule with check_observe_output in agent_output_index::text_stays_one_open_message_until_its_final_entry
}

}
