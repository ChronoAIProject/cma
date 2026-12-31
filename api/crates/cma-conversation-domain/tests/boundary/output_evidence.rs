use cma_conversation_domain::agent_output_index::{
    AgentOutputEvent, AgentOutputTotals, AgentTextOutputTotals, AgentToolOutputState,
};
use cma_conversation_domain::output_evidence::{
    has_open_message, inside_output_turn, matches_certified_turn, matches_open_message,
    matches_output_capture, output_counters_continue, tool_point_valid, validate_indexed_change,
    IndexedToolChangeError, OutputHead, ToolPointRefusal, TurnReferences,
};

const HEAD: OutputHead = OutputHead {
    through: 9,
    runtime_generation: Some(2),
    active_turn: Some(5),
};

#[test]
fn a_reader_must_describe_the_exact_capture() {
    let turn = Some(5);
    assert!(matches_output_capture(true, HEAD, HEAD, turn, turn, turn));
    assert!(matches_output_capture(true, HEAD, HEAD, None, None, None));
    assert!(!matches_output_capture(false, HEAD, HEAD, turn, turn, turn));
    for reader in [
        OutputHead {
            through: 10,
            ..HEAD
        },
        OutputHead {
            runtime_generation: None,
            ..HEAD
        },
        OutputHead {
            active_turn: Some(6),
            ..HEAD
        },
    ] {
        assert!(!matches_output_capture(
            true, reader, HEAD, turn, turn, turn
        ));
    }
    assert!(!matches_output_capture(true, HEAD, HEAD, None, turn, turn));
    assert!(!matches_output_capture(true, HEAD, HEAD, turn, None, turn));
    assert!(!matches_output_capture(true, HEAD, HEAD, turn, turn, None));
}

#[test]
fn an_index_and_its_facts_name_the_same_original_rows() {
    let rows = TurnReferences {
        terminal: Some(9),
        usage: Some(7),
        prewrite: None,
        legacy_model_known: false,
    };
    assert!(matches_certified_turn(true, 9, 9, rows, rows));
    assert!(matches_certified_turn(true, 8, 9, rows, rows));
    assert!(!matches_certified_turn(false, 9, 9, rows, rows));
    assert!(!matches_certified_turn(true, 10, 9, rows, rows));
    for facts in [
        TurnReferences {
            terminal: None,
            ..rows
        },
        TurnReferences {
            usage: Some(8),
            ..rows
        },
        TurnReferences {
            prewrite: Some(4),
            ..rows
        },
        TurnReferences {
            legacy_model_known: true,
            ..rows
        },
    ] {
        assert!(!matches_certified_turn(true, 9, 9, rows, facts));
    }
}

#[test]
fn a_change_comes_from_a_row_of_its_turn() {
    assert!(!inside_output_turn(5, 9, 5));
    assert!(inside_output_turn(5, 9, 6));
    assert!(inside_output_turn(5, 9, 9));
    assert!(!inside_output_turn(5, 9, 10));
}

#[test]
fn neighboring_changes_share_their_counters() {
    let totals = AgentOutputTotals {
        items: 2,
        messages: 1,
        nonempty_messages: 1,
        tool_starts: 1,
        tool_finishes: 0,
        text: AgentTextOutputTotals::default(),
    };
    assert!(output_counters_continue(totals, totals));
    let mut next = totals;
    next.tool_finishes = 1;
    assert!(!output_counters_continue(totals, next));
    next = totals;
    next.text.open_bytes = 1;
    assert!(!output_counters_continue(totals, next));
}

#[test]
fn tool_counter_changes_keep_original_points_and_refusal_order() {
    let mut tool = AgentToolOutputState {
        call_id: "call".into(),
        turn_sequence: 5,
        item_ordinal: 0,
        start_sequence: 6,
        output_sequence: None,
        terminal_sequence: None,
    };
    let empty = AgentOutputTotals::default();
    let started = AgentOutputTotals {
        items: 1,
        tool_starts: 1,
        ..empty
    };
    let finished = AgentOutputTotals {
        tool_finishes: 1,
        ..started
    };
    assert_eq!(
        validate_indexed_change(&tool, 6, 0, &empty, &started),
        Ok(())
    );
    assert_eq!(
        validate_indexed_change(&tool, 6, 0, &empty, &finished),
        Err(IndexedToolChangeError::Counters)
    );
    tool.terminal_sequence = Some(6);
    assert_eq!(
        validate_indexed_change(&tool, 6, 0, &empty, &finished),
        Ok(())
    );

    let mut open = empty;
    open.text.open_bytes = 1;
    assert_eq!(
        validate_indexed_change(&tool, 5, 0, &open, &empty),
        Err(IndexedToolChangeError::References)
    );
    assert_eq!(
        validate_indexed_change(&tool, 6, 0, &open, &empty),
        Err(IndexedToolChangeError::Item)
    );
    tool.terminal_sequence = None;
    tool.output_sequence = Some(7);
    assert_eq!(
        validate_indexed_change(&tool, 7, 0, &started, &finished),
        Err(IndexedToolChangeError::Unrelated)
    );
    tool.terminal_sequence = Some(8);
    assert_eq!(
        validate_indexed_change(&tool, 8, 0, &started, &finished),
        Ok(())
    );
}

#[test]
fn tool_rows_start_update_and_finish_the_named_call() {
    let start = |status| AgentOutputEvent::ToolStarted {
        call_id: "call",
        status,
    };
    let update = |status| AgentOutputEvent::ToolUpdated {
        call_id: "call",
        status,
        output: true,
    };
    let output = AgentOutputEvent::ToolOutput { call_id: "call" };
    assert_eq!(
        tool_point_valid(true, false, "call", start("running")),
        Ok(())
    );
    assert_eq!(
        tool_point_valid(true, true, "call", start("completed")),
        Ok(())
    );
    assert_eq!(
        tool_point_valid(false, true, "call", update("failed")),
        Ok(())
    );
    assert_eq!(tool_point_valid(false, false, "call", output), Ok(()));
    for event in [update("running"), output, AgentOutputEvent::Other] {
        assert_eq!(
            tool_point_valid(true, false, "call", event),
            Err(ToolPointRefusal::Start)
        );
    }
    assert_eq!(
        tool_point_valid(true, false, "other", start("running")),
        Err(ToolPointRefusal::Start)
    );
    assert_eq!(
        tool_point_valid(false, false, "call", AgentOutputEvent::Message { bytes: 1 }),
        Err(ToolPointRefusal::Kind)
    );
    assert_eq!(
        tool_point_valid(false, true, "other", output),
        Err(ToolPointRefusal::Call)
    );
    for event in [start("running"), update("Completed"), output] {
        assert_eq!(
            tool_point_valid(false, true, "call", event),
            Err(ToolPointRefusal::Terminal)
        );
    }
}

#[test]
fn only_the_active_turn_has_an_open_message() {
    let open = AgentTextOutputTotals {
        deltas: 1,
        finished: 0,
        open_bytes: 3,
    };
    assert!(has_open_message(Some(5), 5, open));
    assert!(!has_open_message(Some(6), 5, open));
    assert!(!has_open_message(None, 5, open));
    assert!(!has_open_message(
        Some(5),
        5,
        AgentTextOutputTotals {
            open_bytes: 0,
            ..open
        }
    ));
    assert!(matches_open_message(open, 3));
    assert!(!matches_open_message(open, 2));
    assert!(!matches_open_message(open, 4));
}
