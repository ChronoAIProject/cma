use cma_core_store::agent_log_codec::turn::{
    canonical_turn_digits, indexed_turn_read, stored_turn_read, turn_digits, turn_event, turn_write, LogEvent, StoredOrdinal,
    TurnEvent, TurnWrite,
};
use vstd::prelude::*;

verus! {

fn writer_keeps_the_terminal_coordinate_before_clearing_the_cursor() {
    let wrong_start = turn_write(Some(5), 7, TurnEvent::Started(8));
    let closing = turn_write(Some(5), 7, TurnEvent::Finished(5));
    let new_turn = turn_write(Some(5), 7, TurnEvent::Started(7));
    assert(wrong_start is Conflict // checks turn_write_rule with writer_keeps_the_terminal_coordinate_before_clearing_the_cursor in agent_log_codec_turn::writing_turn_coordinates_keeps_cursor_error_and_closing_order
        && (closing matches TurnWrite::Indexed { turn: 5, ordinal: 3, next: None })
        && (new_turn matches TurnWrite::Indexed { turn: 7, ordinal: 1, next: Some(7) }));
}

fn reader_requires_the_canonical_positive_turn_and_original_terminal() {
    proof {
        reveal_strlit("5");
        reveal_strlit("05");
    }
    assert(canonical_turn_digits(5) == "5"@) by (compute);
    assert("5"@.len() != "05"@.len());
    let exact = indexed_turn_read(7, 3, Some("5"), TurnEvent::Finished(5));
    let wrong_terminal = indexed_turn_read(7, 3, Some("5"), TurnEvent::Finished(4));
    let padded = indexed_turn_read(7, 3, Some("05"), TurnEvent::Finished(5));
    let absent = indexed_turn_read(7, 3, None, TurnEvent::Finished(5));
    assert(exact && !wrong_terminal && !padded && !absent); // checks indexed_turn_read_rule with reader_requires_the_canonical_positive_turn_and_original_terminal in agent_log_codec_turn::reading_turn_coordinates_keeps_the_unindexed_legacy_path
}

fn turn_string_preserves_the_full_unsigned_range() {
    proof {
        reveal_strlit("18446744073709551615");
    }
    assert(canonical_turn_digits(u64::MAX) == "18446744073709551615"@) by (compute);
    let rendered = turn_digits(u64::MAX);
    assert(rendered@ == "18446744073709551615"@); // checks turn_digits_rule with turn_string_preserves_the_full_unsigned_range in agent_log_codec_turn::writing_turn_coordinates_keeps_cursor_error_and_closing_order
}

fn only_the_three_turn_endings_finish_their_own_turn() {
    let started = turn_event(LogEvent::TurnStarted(4));
    let completed = turn_event(LogEvent::TurnCompleted(5));
    let failed = turn_event(LogEvent::TurnFailed(6));
    let interrupted = turn_event(LogEvent::TurnInterrupted(7));
    let stopped = turn_event(LogEvent::Stopped);
    let deleted = turn_event(LogEvent::Deleted);
    let other = turn_event(LogEvent::Other);
    assert(started == TurnEvent::Started(4) // checks turn_event_rule with only_the_three_turn_endings_finish_their_own_turn in agent_log_codec_turn::each_stored_event_keeps_its_turn_meaning
        && completed == TurnEvent::Finished(5) && failed == TurnEvent::Finished(6)
        && interrupted == TurnEvent::Finished(7) && stopped is StoppedOrDeleted
        && deleted is StoppedOrDeleted && other is Other);
}

fn only_a_missing_or_null_ordinal_keeps_the_unindexed_form(event: TurnEvent) {
    proof { reveal_strlit("5"); }
    let missing = stored_turn_read(7, StoredOrdinal::Missing, None, TurnEvent::Finished(5));
    let null = stored_turn_read(7, StoredOrdinal::Null, None, TurnEvent::Finished(5));
    let narrow = stored_turn_read(7, StoredOrdinal::Int32(3), None, TurnEvent::Finished(5));
    let wide = stored_turn_read(7, StoredOrdinal::Int64(3), None, TurnEvent::Finished(5));
    let other = stored_turn_read(7, StoredOrdinal::Other, Some("5"), event);
    assert(missing && null && !narrow && !wide && !other); // checks stored_turn_read_rule with only_a_missing_or_null_ordinal_keeps_the_unindexed_form in agent_log_bson_views::a_log_row_is_read_by_the_type_of_its_ordinal
}

}
