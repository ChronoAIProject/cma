use cma_core_store::agent_log_segments::reads::source::{
    check_source_row, turn_witness, DecodedSource, SourceEvent,
};
use vstd::prelude::*;

verus! {

fn source_row_checks_the_original_agent_and_position_before_the_tag() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("foreign");
    }
    let first = check_source_row("agent", DecodedSource { agent: "agent", sequence: 1, event: SourceEvent::Created }, 1, 2);
    let wrong_owner = check_source_row("agent", DecodedSource { agent: "foreign", sequence: 1, event: SourceEvent::Other }, 1, 2);
    let wrong_tag = check_source_row("agent", DecodedSource { agent: "agent", sequence: 1, event: SourceEvent::Other }, 1, 2);
    let outside = check_source_row("agent", DecodedSource { agent: "agent", sequence: 2, event: SourceEvent::Other }, 2, 1);
    assert(first is Accepted && wrong_owner is SequenceConflict && wrong_tag is InvalidCreation && outside is SequenceConflict); // checks decoded_source_row_rule with source_row_checks_the_original_agent_and_position_before_the_tag in agent_log_segment_source::source_identity_refuses_a_wrong_agent_before_a_missing_creation_tag
}

fn retained_start_requires_the_exact_original_embedded_turn() {
    let exact = turn_witness("agent", 7, Some(DecodedSource { agent: "agent", sequence: 7, event: SourceEvent::TurnStarted(7) }));
    let wrong = turn_witness("agent", 7, Some(DecodedSource { agent: "agent", sequence: 7, event: SourceEvent::TurnStarted(8) }));
    let later = turn_witness("agent", 7, Some(DecodedSource { agent: "agent", sequence: 8, event: SourceEvent::TurnStarted(7) }));
    let absent = turn_witness("agent", 7, None);
    assert(exact && !wrong && !later && !absent); // checks retained_turn_witness_rule with retained_start_requires_the_exact_original_embedded_turn in agent_log_segment_source::retained_turn_matches_the_agent_row_and_embedded_start
}

}
