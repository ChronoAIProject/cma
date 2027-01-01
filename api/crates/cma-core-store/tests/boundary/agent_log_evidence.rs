use cma_core_store::agent_log_segments::evidence_rules::{
    evidence_position_is_valid, tool_chronology_is_valid, ToolChronology,
};

#[test]
fn tool_evidence_is_bounded_by_the_original_turn_and_live_head() {
    let tool = ToolChronology {
        turn: 3,
        start: 4,
        item_ordinal: 0,
        output: Some(5),
        terminal: Some(4),
    };
    assert!(tool_chronology_is_valid(tool, 5));
    assert!(!tool_chronology_is_valid(tool, 4));
    assert!(tool_chronology_is_valid(tool, 9_007_199_254_740_991));
    assert!(!tool_chronology_is_valid(tool, 9_007_199_254_740_992));
    assert!(!tool_chronology_is_valid(
        ToolChronology {
            output: Some(4),
            ..tool
        },
        5
    ));
    assert!(!tool_chronology_is_valid(
        ToolChronology {
            terminal: Some(3),
            ..tool
        },
        5
    ));
    assert!(!tool_chronology_is_valid(
        ToolChronology {
            item_ordinal: 1,
            ..tool
        },
        5
    ));
}

#[test]
fn stored_evidence_cannot_exceed_the_current_head_coordinate() {
    assert!(evidence_position_is_valid(1, 1, 5, 8));
    assert!(evidence_position_is_valid(5, 8, 5, 8));
    assert!(!evidence_position_is_valid(6, 8, 5, 8));
    assert!(!evidence_position_is_valid(5, 9, 5, 8));
    assert!(!evidence_position_is_valid(0, 8, 5, 8));
    assert!(!evidence_position_is_valid(5, 0, 5, 8));
}
