#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnEvent {
    Started(u64),
    Finished(u64),
    StoppedOrDeleted,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnWrite {
    Conflict,
    Legacy,
    Indexed {
        turn: u64,
        ordinal: u64,
        next: Option<u64>,
    },
}

/// Plan the stored turn coordinates and the cursor after a successful write.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_write_rule(previous, sequence, event, result),
))]
pub fn turn_write(previous: Option<u64>, sequence: u64, event: TurnEvent) -> TurnWrite {
    let active = match event {
        TurnEvent::Started(turn) => {
            if turn != sequence {
                return TurnWrite::Conflict;
            }
            Some(turn)
        }
        _ => previous,
    };
    let Some(turn) = active else {
        return TurnWrite::Legacy;
    };
    let Some(offset) = sequence.checked_sub(turn) else {
        return TurnWrite::Conflict;
    };
    let Some(ordinal) = offset.checked_add(1) else {
        return TurnWrite::Conflict;
    };
    let next = match event {
        TurnEvent::Finished(_) | TurnEvent::StoppedOrDeleted => None,
        _ => Some(turn),
    };
    TurnWrite::Indexed {
        turn,
        ordinal,
        next,
    }
}

/// Render the canonical unsigned decimal spelling of a turn.
#[cfg_attr(verus_keep_ghost, verus_spec(text =>
    ensures turn_digits_rule(value, text@),
    decreases value,
))]
pub fn turn_digits(value: u64) -> String {
    let mut text = if value < 10 {
        String::new()
    } else {
        turn_digits(value / 10)
    };
    let digit = (b'0' + (value % 10) as u8) as char;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost prefix = text@;
    }
    text.push(digit);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(canonical_turn_digits, 2);
        assert(text@ =~= canonical_turn_digits(value));
        assert(text@.drop_last() =~= prefix);
        assert(text@.last() == digit);
        if value < 10 {
            assert(decimal_value(prefix) == 0);
            assert(digit as int - '0' as int == value as int);
        } else {
            assert(decimal_value(prefix) == (value / 10) as int);
            assert(digit as int - '0' as int == (value % 10) as int);
        }
        assert(decimal_value(text@) == 10 * decimal_value(prefix) + digit as int - '0' as int);
    }
    text
}

/// Check the stored turn text and event against the row position and ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures indexed_turn_read_rule(sequence, ordinal, turn_text, event, result),
))]
pub fn indexed_turn_read(
    sequence: i64,
    ordinal: i64,
    turn_text: Option<&str>,
    event: TurnEvent,
) -> bool {
    if ordinal < 1 || sequence < 1 {
        return false;
    }
    let turn = sequence - (ordinal - 1);
    if turn < 1 {
        return false;
    }
    let Some(stored) = turn_text else {
        return false;
    };
    if stored != turn_digits(turn as u64).as_str() {
        return false;
    }
    match event {
        TurnEvent::Started(start) => ordinal == 1 && start == turn as u64,
        TurnEvent::Finished(finished) => ordinal != 1 && finished == turn as u64,
        _ => ordinal != 1,
    }
}

/// The Agent log events that can carry or end a turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogEvent {
    TurnStarted(u64),
    TurnCompleted(u64),
    TurnFailed(u64),
    TurnInterrupted(u64),
    Stopped,
    Deleted,
    Other,
}

/// Rule — Completion, failure and interruption finish their own turn. Stop and Delete end any turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_event_rule(event, result),
))]
pub fn turn_event(event: LogEvent) -> TurnEvent {
    match event {
        LogEvent::TurnStarted(turn) => TurnEvent::Started(turn),
        LogEvent::TurnCompleted(turn) => TurnEvent::Finished(turn),
        LogEvent::TurnFailed(turn) => TurnEvent::Finished(turn),
        LogEvent::TurnInterrupted(turn) => TurnEvent::Finished(turn),
        LogEvent::Stopped => TurnEvent::StoppedOrDeleted,
        LogEvent::Deleted => TurnEvent::StoppedOrDeleted,
        LogEvent::Other => TurnEvent::Other,
    }
}

/// The stored ordinal of a log row by its BSON type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredOrdinal {
    Missing,
    Null,
    Int32(i32),
    Int64(i64),
    Other,
}

/// A row without an ordinal keeps the unindexed form. An ordinal that is no integer is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_turn_read_rule(sequence, ordinal, turn_text, event, result),
))]
pub fn stored_turn_read(
    sequence: i64,
    ordinal: StoredOrdinal,
    turn_text: Option<&str>,
    event: TurnEvent,
) -> bool {
    let ordinal = match ordinal {
        StoredOrdinal::Missing | StoredOrdinal::Null => return true,
        StoredOrdinal::Int32(value) => value as i64,
        StoredOrdinal::Int64(value) => value,
        StoredOrdinal::Other => return false,
    };
    indexed_turn_read(sequence, ordinal, turn_text, event)
}
