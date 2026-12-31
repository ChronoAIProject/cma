use cma_core_store::agent_log_segments::transcript_materialize::messages::{
    message_action, message_bytes, MessageAction, TranscriptEvent,
};
use vstd::prelude::*;

verus! {

fn message_disposition_keeps_the_turn_interval_and_role() {
    let before = message_action(5, Some(8), 4, TranscriptEvent::Agent(19u64));
    let first = message_action(5, Some(8), 5, TranscriptEvent::Owner(17u64));
    let last = message_action(5, Some(8), 8, TranscriptEvent::Agent(19u64));
    let after = message_action(5, Some(8), 9, TranscriptEvent::Agent(19u64));
    let missing = message_action(5, None, 5, TranscriptEvent::<u64>::Start(4));
    let skip = message_action(5, None, 5, TranscriptEvent::<u64>::Start(5));
    assert(before is Corrupt && (first matches MessageAction::Owner(17)) // checks transcript_message_action_rule with message_disposition_keeps_the_turn_interval_and_role in agent_log_transcript_messages::append_charges_both_arrays_and_stops_at_the_first_unaffordable_message
        && (last matches MessageAction::Agent(19)) && after is Corrupt
        && missing is Corrupt && skip is Skip);
}

fn message_size_includes_each_original_separator() {
    let owner = message_bytes(20, 5, true, None);
    let agent_first = message_bytes(20, 5, true, Some((3, false)));
    let agent_next = message_bytes(20, 5, true, Some((3, true)));
    let overflow = message_bytes(usize::MAX, 1, false, None);
    assert(owner == Some(26usize) && agent_first == Some(29usize) && agent_next == Some(30usize) && overflow == None); // checks transcript_bytes_rule with message_size_includes_each_original_separator in agent_log_transcript_messages::append_charges_both_arrays_and_stops_at_the_first_unaffordable_message
}

}
