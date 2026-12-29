#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
verus! {
    pub open spec fn agui_position(
        global: Option<u64>,
        turn: Option<u64>,
        local: Option<u64>,
        position: Option<(u64, Option<u64>)>,
    ) -> bool {
        match turn {
            None => position == if local.is_none() {
                Some((global.unwrap_or(0), None))
            } else {
                None
            },
            Some(turn_id) => {
                let first = turn_id as int - 1;
                match position {
                    Some((after, resolved_turn)) =>
                        resolved_turn == turn && first >= 0 && after >= first
                        && match global {
                            Some(cursor) => after == cursor,
                            None => after == first + local.unwrap_or(0),
                        }
                        && match local {
                            Some(cursor) => after == first + cursor,
                            None => true,
                        },
                    None => first < 0 || match (global, local) {
                        (Some(cursor), Some(offset)) => cursor != first + offset,
                        (Some(cursor), None) => cursor < first,
                        (None, offset) => first + offset.unwrap_or(0) > u64::MAX as int,
                    },
                }
            },
        }
    }

    pub open spec fn agui_resume(
        query_after: u64,
        turn: Option<u64>,
        header: Option<u64>,
        result: Option<u64>,
    ) -> bool {
        match result {
            Some(after) => after == header.unwrap_or(query_after)
                && match (header, turn) {
                    (Some(_), Some(turn_id)) => turn_id > 0 && after >= turn_id as int - 1,
                    _ => true,
                },
            None => match (header, turn) {
                (Some(after), Some(turn_id)) => turn_id == 0 || after < turn_id as int - 1,
                _ => false,
            },
        }
    }

    pub open spec fn event_cursor_rule(
        sequence: Option<u64>, head: u64, exact_incarnation: bool,
    ) -> Result<u64, CursorRefusal> {
        match sequence {
            None => Err(CursorRefusal::Malformed),
            Some(event) if exact_incarnation && event <= head => Ok(event),
            Some(_) if exact_incarnation => Err(CursorRefusal::BeyondHead),
            Some(_) => Err(CursorRefusal::WrongIncarnation),
        }
    }

    pub open spec fn page_cursor_rule(
        after: Option<u64>, through: Option<u64>, head: u64, exact_incarnation: bool,
    ) -> Result<(u64, u64), CursorRefusal> {
        match (after, through) {
            (Some(start), Some(end)) => {
                if exact_incarnation && start < end && end <= head {
                    Ok((end, start))
                } else if exact_incarnation && start < end {
                    Err(CursorRefusal::BeyondHead)
                } else if exact_incarnation {
                    Err(CursorRefusal::Malformed)
                } else {
                    Err(CursorRefusal::WrongIncarnation)
                }
            }
            _ => Err(CursorRefusal::Malformed),
        }
    }

    pub open spec fn incarnation_rule(bytes: Seq<u8>) -> bool {
        bytes.len() == 64 && forall|i: int| 0 <= i < bytes.len()
            ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
    }

    pub open spec fn event_query_rule(bytes: usize) -> bool {
        bytes <= 1_024
    }

    pub open spec fn snapshot_limit_rule(decoded: Option<u64>, limit: Option<u16>) -> bool {
        let value = decoded.unwrap_or(0);
        let allowed = 1 <= value <= 200;
        match limit {
            Some(limit) => allowed && limit as u64 == value,
            None => !allowed,
        }
    }

    pub open spec fn initial_paged_replay_rule(after: Option<u64>, next: Option<u64>) -> bool {
        match (after, next) {
            (None, _) => next == Some(0),
            (Some(last), Some(next)) => next as int == last + 1,
            (Some(last), None) => last == u64::MAX,
        }
    }

    pub open spec fn launch_step_rule(previous: u64, same_launch: bool, seq: u64) -> Option<u64> {
        if same_launch && previous < seq {
            Some(seq)
        } else {
            None
        }
    }

    pub open spec fn responses_replay_rule(
        query: Result<Option<u64>, ()>,
        header: ReplayHeader,
    ) -> Result<Option<u64>, ReplayRefusal> {
        match (query, header) {
            (Err(()), _) => Err(ReplayRefusal::Query),
            (Ok(_), ReplayHeader::Multiple) => Err(ReplayRefusal::MultipleHeaders),
            (Ok(_), ReplayHeader::Invalid) => Err(ReplayRefusal::InvalidHeader),
            (Ok(Some(query_cursor)), ReplayHeader::Sequence(header_cursor)) =>
                if query_cursor == header_cursor {
                    Ok(Some(query_cursor))
                } else {
                    Err(ReplayRefusal::Disagreement)
                },
            (Ok(None), ReplayHeader::Sequence(cursor)) => Ok(Some(cursor)),
            (Ok(cursor), ReplayHeader::Missing) => Ok(cursor),
        }
    }

}

/// Resolve an AG-UI query's global cursor against an optional turn-local offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_position(global, turn, local, result)))]
pub fn agui_query_position(
    global: Option<u64>,
    turn: Option<u64>,
    local: Option<u64>,
) -> Option<(u64, Option<u64>)> {
    let Some(turn_id) = turn else {
        return if local.is_none() {
            Some((global.unwrap_or(0), None))
        } else {
            None
        };
    };
    let first = turn_id.checked_sub(1)?;
    let after = match (global, local) {
        (Some(cursor), Some(offset)) if first.checked_add(offset) == Some(cursor) => cursor,
        (Some(_), Some(_)) => return None,
        (Some(cursor), None) if cursor >= first => cursor,
        (Some(_), None) => return None,
        (None, offset) => first.checked_add(offset.unwrap_or(0))?,
    };
    Some((after, turn))
}

/// A reconnect header takes precedence over an already validated query cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_resume(query_after, turn, header, result)))]
pub fn agui_reconnect_position(
    query_after: u64,
    turn: Option<u64>,
    header: Option<u64>,
) -> Option<u64> {
    let Some(after) = header else {
        return Some(query_after);
    };
    if let Some(turn_id) = turn {
        let first = turn_id.checked_sub(1)?;
        if after < first {
            return None;
        }
    }
    Some(after)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CursorRefusal {
    Malformed,
    WrongIncarnation,
    BeyondHead,
}

// Rule — Accept at most 1,024 raw query bytes before decoding any Agent event query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_query_rule(bytes)))]
pub fn event_query_fits(bytes: usize) -> bool {
    bytes <= 1024
}

// Rule — An explicit Agent snapshot limit is a decoded number from 1 through 200.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_limit_rule(decoded, result)))]
pub fn snapshot_limit(decoded: Option<u64>) -> Option<u16> {
    let Some(value) = decoded else {
        return None;
    };
    if value == 0 || value > 200 {
        return None;
    }
    Some(value as u16)
}

// Rule — A paged Responses replay begins at zero or strictly after the supplied sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_paged_replay_rule(after, result)))]
pub fn initial_paged_replay(after: Option<u64>) -> Option<u64> {
    match after {
        Some(last) => last.checked_add(1),
        None => Some(0),
    }
}

/// Release a stored Launch event only for this Launch and strictly after the previous event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_step_rule(previous, same_launch, seq)))]
pub fn launch_step(previous: u64, same_launch: bool, seq: u64) -> Option<u64> {
    if !same_launch || seq <= previous {
        return None;
    }
    Some(seq)
}

/// A cursor's sequence must decode before testing its incarnation or stream head.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == event_cursor_rule(sequence, head, exact_incarnation)
))]
pub fn event_cursor(
    sequence: Option<u64>,
    head: u64,
    exact_incarnation: bool,
) -> Result<u64, CursorRefusal> {
    let Some(sequence) = sequence else {
        return Err(CursorRefusal::Malformed);
    };
    if !exact_incarnation {
        return Err(CursorRefusal::WrongIncarnation);
    }
    if sequence > head {
        return Err(CursorRefusal::BeyondHead);
    }
    Ok(sequence)
}

/// Check decoded coordinates, incarnation, forward progress, then the durable head.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == page_cursor_rule(after, through, head, exact_incarnation)
))]
pub fn page_cursor(
    after: Option<u64>,
    through: Option<u64>,
    head: u64,
    exact_incarnation: bool,
) -> Result<(u64, u64), CursorRefusal> {
    let (Some(after), Some(through)) = (after, through) else {
        return Err(CursorRefusal::Malformed);
    };
    if !exact_incarnation {
        return Err(CursorRefusal::WrongIncarnation);
    }
    if after >= through {
        return Err(CursorRefusal::Malformed);
    }
    if through > head {
        return Err(CursorRefusal::BeyondHead);
    }
    Ok((through, after))
}

/// Incarnations in both Agent event cursor types are 64 lowercase hex digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == incarnation_rule(bytes@)))]
pub fn valid_incarnation(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len() == 64,
            forall|i: int| 0 <= i < index
                ==> (48 <= #[trigger] bytes@[i] <= 57 || 97 <= bytes@[i] <= 102),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || b'a' <= byte && byte <= b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplayHeader {
    Missing,
    Multiple,
    Invalid,
    Sequence(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplayRefusal {
    Query,
    MultipleHeaders,
    InvalidHeader,
    Disagreement,
}

/// Responses replay requires independently supplied cursors to agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == responses_replay_rule(query, header)))]
pub fn responses_replay_cursor(
    query: Result<Option<u64>, ()>,
    header: ReplayHeader,
) -> Result<Option<u64>, ReplayRefusal> {
    let Ok(query) = query else {
        return Err(ReplayRefusal::Query);
    };
    let header = match header {
        ReplayHeader::Missing => return Ok(query),
        ReplayHeader::Multiple => return Err(ReplayRefusal::MultipleHeaders),
        ReplayHeader::Invalid => return Err(ReplayRefusal::InvalidHeader),
        ReplayHeader::Sequence(cursor) => cursor,
    };
    if let Some(query) = query {
        if query != header {
            return Err(ReplayRefusal::Disagreement);
        }
    }
    Ok(Some(header))
}
