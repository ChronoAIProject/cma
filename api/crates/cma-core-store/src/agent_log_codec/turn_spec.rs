use super::key::decimal_value;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn turn_write_rule(
    previous: Option<u64>, sequence: u64, event: TurnEvent, result: TurnWrite,
) -> bool {
    let selected = match event {
        TurnEvent::Started(turn) => Some(turn),
        _ => previous,
    };
    let allowed_start = match event {
        TurnEvent::Started(turn) => turn == sequence,
        _ => true,
    };
    let representable = match selected {
        Some(turn) => 1 <= sequence as int - turn as int + 1 <= u64::MAX,
        None => true,
    };
    match result {
        TurnWrite::Conflict => !(allowed_start && representable),
        TurnWrite::Legacy => allowed_start && selected is None,
        TurnWrite::Indexed { turn, ordinal, next } => {
            &&& allowed_start && representable
            &&& selected == Some(turn)
            &&& ordinal as int == sequence as int - turn as int + 1
            &&& match event {
                TurnEvent::Finished(_) | TurnEvent::StoppedOrDeleted => next is None,
                _ => next == selected,
            }
        }
    }
}

pub open spec fn indexed_turn_read_rule(
    sequence: i64, ordinal: i64, turn_text: Option<&str>, event: TurnEvent, result: bool,
) -> bool {
    let turn = sequence as int - ordinal as int + 1;
    let addressed = ordinal > 0 && turn > 0
        && (turn_text matches Some(text) && text@ == canonical_turn_digits(turn as u64));
    let event_matches = match event {
        TurnEvent::Started(start) => ordinal == 1 && start as int == turn,
        TurnEvent::Finished(finished) => ordinal > 1 && finished as int == turn,
        _ => ordinal > 1,
    };
    result == (addressed && event_matches)
}

pub open spec fn canonical_turn_digits(value: u64) -> Seq<char>
    decreases value,
{
    let digit = (b'0' + (value % 10) as u8) as char;
    if value < 10 {
        seq![digit]
    } else {
        canonical_turn_digits(value / 10).push(digit)
    }
}

pub open spec fn turn_digits_rule(value: u64, text: Seq<char>) -> bool {
    &&& text == canonical_turn_digits(value)
    &&& text.len() > 0
    &&& (text[0] == '0' <==> value == 0)
    &&& forall |i: int| 0 <= i < text.len() ==> '0' <= #[trigger] text[i] <= '9'
    &&& decimal_value(text) == value as int
}

pub open spec fn turn_event_rule(event: LogEvent, result: TurnEvent) -> bool {
    match event {
        LogEvent::TurnStarted(turn) => result == TurnEvent::Started(turn),
        LogEvent::TurnCompleted(turn) => result == TurnEvent::Finished(turn),
        LogEvent::TurnFailed(turn) => result == TurnEvent::Finished(turn),
        LogEvent::TurnInterrupted(turn) => result == TurnEvent::Finished(turn),
        LogEvent::Stopped => result == TurnEvent::StoppedOrDeleted,
        LogEvent::Deleted => result == TurnEvent::StoppedOrDeleted,
        LogEvent::Other => result == TurnEvent::Other,
    }
}

pub open spec fn stored_turn_read_rule(
    sequence: i64, ordinal: StoredOrdinal, turn_text: Option<&str>, event: TurnEvent, result: bool,
) -> bool {
    match ordinal {
        StoredOrdinal::Missing | StoredOrdinal::Null => result,
        StoredOrdinal::Int32(value) => indexed_turn_read_rule(sequence, value as i64, turn_text, event, result),
        StoredOrdinal::Int64(value) => indexed_turn_read_rule(sequence, value, turn_text, event, result),
        StoredOrdinal::Other => !result,
    }
}

}
