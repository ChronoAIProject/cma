use cma_conversation_domain::agent_output_index::{
    AgentOutputChange, AgentOutputEvent, AgentOutputTotals, AgentTextOutputTotals,
    AgentToolOutputState,
};
use cma_conversation_domain::output_change_rules::{
    output_call, output_change_valid, recorded_tool_valid, tool_change_valid,
};

fn tool(start: u64, output: Option<u64>, terminal: Option<u64>) -> AgentToolOutputState {
    AgentToolOutputState {
        call_id: "call".into(),
        turn_sequence: 2,
        item_ordinal: 0,
        start_sequence: start,
        output_sequence: output,
        terminal_sequence: terminal,
    }
}

fn totals(items: u64, tool_starts: u64, tool_finishes: u64) -> AgentOutputTotals {
    AgentOutputTotals {
        items,
        tool_starts,
        tool_finishes,
        ..AgentOutputTotals::default()
    }
}

fn start() -> AgentOutputChange {
    AgentOutputChange {
        turn_sequence: 2,
        ordinal: 0,
        source_sequence: 3,
        before: totals(0, 0, 0),
        after: totals(1, 1, 0),
        item_ordinal: 0,
        message_ordinal: None,
        tool: Some(tool(3, None, None)),
    }
}

fn finish() -> AgentOutputChange {
    AgentOutputChange {
        turn_sequence: 2,
        ordinal: 1,
        source_sequence: 5,
        before: totals(1, 1, 0),
        after: totals(1, 1, 1),
        item_ordinal: 0,
        message_ordinal: None,
        tool: Some(tool(3, Some(4), Some(5))),
    }
}

#[test]
fn only_the_three_tool_events_name_a_call() {
    let (call_id, status) = ("call", "completed");
    for event in [
        AgentOutputEvent::ToolStarted { call_id, status },
        AgentOutputEvent::ToolUpdated {
            call_id,
            status,
            output: true,
        },
        AgentOutputEvent::ToolOutput { call_id },
    ] {
        assert_eq!(output_call(event), Some("call"));
    }
    for event in [
        AgentOutputEvent::TurnStarted { turn_sequence: 2 },
        AgentOutputEvent::Text {
            offset: 0,
            bytes: 4,
        },
        AgentOutputEvent::Message { bytes: 4 },
        AgentOutputEvent::Other,
    ] {
        assert_eq!(output_call(event), None);
    }
}

#[test]
fn a_recorded_tool_stays_inside_its_turn_and_source() {
    assert!(recorded_tool_valid(&tool(3, Some(4), Some(5)), 5));
    assert!(recorded_tool_valid(&tool(5, None, Some(5)), 5));
    for (tool, through) in [
        (tool(2, None, None), 5),
        (tool(6, None, None), 5),
        (tool(3, Some(3), None), 5),
        (tool(3, Some(6), None), 5),
        (tool(3, None, Some(2)), 5),
        (tool(3, None, Some(6)), 5),
        (tool(3, None, None), 9_007_199_254_740_992),
    ] {
        assert!(!recorded_tool_valid(&tool, through), "{tool:?} {through}");
    }
    let mut position = tool(3, None, None);
    position.item_ordinal = 1;
    assert!(!recorded_tool_valid(&position, 5));
    position.start_sequence = 4;
    assert!(recorded_tool_valid(&position, 5));
    position.turn_sequence = 0;
    assert!(!recorded_tool_valid(&position, 5));
}

#[test]
fn a_tool_change_counts_exactly_what_its_row_did() {
    let change = start();
    assert!(tool_change_valid(&change, &tool(3, None, None)));
    assert!(!tool_change_valid(&change, &tool(3, None, Some(3))));
    assert!(!tool_change_valid(&change, &tool(4, None, None)));
    let mut both = start();
    both.after.tool_finishes = 1;
    assert!(tool_change_valid(&both, &tool(3, None, Some(3))));
    let mut open = start();
    open.before.text = AgentTextOutputTotals {
        deltas: 1,
        finished: 0,
        open_bytes: 4,
    };
    open.after.text = open.before.text;
    assert!(!tool_change_valid(&open, &tool(3, None, None)));
    for change in [
        |after: &mut AgentOutputTotals| after.items += 1,
        |after: &mut AgentOutputTotals| after.tool_starts += 1,
        |after: &mut AgentOutputTotals| after.tool_finishes += 1,
        |after: &mut AgentOutputTotals| after.messages += 1,
        |after: &mut AgentOutputTotals| after.nonempty_messages += 1,
        |after: &mut AgentOutputTotals| after.text.deltas += 1,
        |after: &mut AgentOutputTotals| after.text.finished += 1,
        |after: &mut AgentOutputTotals| after.text.open_bytes += 1,
    ] {
        let mut other = start();
        change(&mut other.after);
        assert!(!tool_change_valid(&other, &tool(3, None, None)));
    }
}

#[test]
fn a_change_is_one_message_or_one_tool_step_at_its_position() {
    assert!(output_change_valid(&start()));
    assert!(output_change_valid(&finish()));
    assert!(finish().is_valid());
    let message = AgentOutputChange {
        after: AgentOutputTotals {
            items: 1,
            messages: 1,
            nonempty_messages: 1,
            ..AgentOutputTotals::default()
        },
        message_ordinal: Some(0),
        tool: None,
        ..start()
    };
    assert!(output_change_valid(&message));
    for change in [
        |change: &mut AgentOutputChange| change.message_ordinal = Some(0),
        |change: &mut AgentOutputChange| change.tool = None,
        |change: &mut AgentOutputChange| change.ordinal = 0,
        |change: &mut AgentOutputChange| change.ordinal = 2,
        |change: &mut AgentOutputChange| change.item_ordinal = 1,
        |change: &mut AgentOutputChange| change.turn_sequence = 0,
        |change: &mut AgentOutputChange| change.source_sequence = 2,
        |change: &mut AgentOutputChange| change.before.items = 2,
        |change: &mut AgentOutputChange| change.after.items = 2,
    ] {
        let mut other = finish();
        change(&mut other);
        assert!(!output_change_valid(&other), "{other:?}");
    }
}
