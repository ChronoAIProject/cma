use crate::decimal_cursor::parse_decimal;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
verus! {
    pub open spec fn percent_triplet_at(bytes: Seq<u8>, index: int) -> bool {
        let following = |byte: u8| b'0' <= byte <= b'9' || b'A' <= byte <= b'F' || b'a' <= byte <= b'f';
        bytes[index] != b'%' ||
            (index + 2 < bytes.len() && following(bytes[index + 1]) && following(bytes[index + 2]))
    }

    pub open spec fn percent_encoding_rule(bytes: Seq<u8>) -> bool {
        forall|index: int| 0 <= index < bytes.len() ==> #[trigger] percent_triplet_at(bytes, index)
    }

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

    pub open spec fn page_coordinates_rule(
        parts: [&str; 4], expected: &str, head: u64,
    ) -> Result<(u64, u64), CursorRefusal> {
        page_cursor_rule(
            crate::decimal_cursor::decoded_decimal(parts@[3]),
            crate::decimal_cursor::decoded_decimal(parts@[2]),
            head,
            parts@[1]@ == expected@,
        )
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

    pub open spec fn tail_query_rule<'a>(
        follow: Option<bool>,
        query: Option<&'a str>,
        header: TailHeader<'a>,
    ) -> Result<(Option<&'a str>, bool), TailRefusal> {
        match (follow, header) {
            (None, _) | (_, TailHeader::Repeated) => Err(TailRefusal::Query),
            (Some(_), TailHeader::Invalid) => Err(TailRefusal::Cursor),
            (Some(follow), TailHeader::Missing) => Ok((query, follow)),
            (Some(follow), TailHeader::Cursor(text)) => match query {
                None => Ok((Some(text), follow)),
                Some(cursor) if cursor@ == text@ => Ok((query, follow)),
                Some(_) => Err(TailRefusal::Cursor),
            },
        }
    }

    pub open spec fn binding_principal_rule(caller_matches: bool, expected: Option<u64>, actual: u64) -> bool {
        caller_matches && match expected {
            None => true,
            Some(generation) => actual == generation,
        }
    }

    pub open spec fn live_release_rule(
        event_wake: bool,
        released: (Option<u64>, Option<u64>),
        current: (Option<u64>, Option<u64>),
    ) -> FragmentRelease {
        if current == released {
            FragmentRelease::Deliver
        } else {
            FragmentRelease::Defer { catch_up: event_wake }
        }
    }

    pub open spec fn indexed_text_delta_rule(
        offset: u32, content_bytes: usize, before: (u64, u32), after: (u64, u32),
    ) -> bool {
        after.0 > before.0 && offset == before.1 && after.1 as int == offset as int + content_bytes as int
    }

    pub open spec fn tool_position_rule(expected: (u64, u64), observed: (u64, u64)) -> bool {
        expected == observed
    }

    pub open spec fn approval_projection_rule(requested: bool, review: bool, event: ApprovalEvent) -> ApprovalProjection {
        match (requested, event, review) {
            (_, ApprovalEvent::Other, _) | (true, ApprovalEvent::Resolved, _) => ApprovalProjection::Keep,
            (false, _, _) => ApprovalProjection::Refuse,
            (true, ApprovalEvent::Requested, true) => ApprovalProjection::ShowInbox,
            (true, ApprovalEvent::Requested, false) => ApprovalProjection::ClearInbox,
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

// Rule — Every percent escape has exactly two following ASCII hex digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == percent_encoding_rule(bytes@)))]
pub fn well_formed_percent_encoding(bytes: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] percent_triplet_at(bytes@, i),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        if bytes.len() - index < 3
            || !bytes[index + 1].is_ascii_hexdigit()
            || !bytes[index + 2].is_ascii_hexdigit()
        {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!percent_triplet_at(bytes@, index as int)); }
            return false;
        }
        index += 3;
    }
    true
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TailHeader<'a> {
    Missing,
    Repeated,
    Invalid,
    Cursor(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TailRefusal {
    Query,
    Cursor,
}

// Rule — Reject invalid follow or duplicate headers first and require both cursor sources to agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == tail_query_rule(follow, query, header)))]
pub fn tail_query<'a>(
    follow: Option<bool>,
    query: Option<&'a str>,
    header: TailHeader<'a>,
) -> Result<(Option<&'a str>, bool), TailRefusal> {
    let Some(follow) = follow else {
        return Err(TailRefusal::Query);
    };
    let header = match header {
        TailHeader::Missing => None,
        TailHeader::Repeated => return Err(TailRefusal::Query),
        TailHeader::Invalid => return Err(TailRefusal::Cursor),
        TailHeader::Cursor(text) => Some(text),
    };
    if let (Some(query), Some(header)) = (query, header) {
        if query != header {
            return Err(TailRefusal::Cursor);
        }
    }
    Ok((if query.is_some() { query } else { header }, follow))
}

// Rule — Use a binding principal only for its own caller and selected generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_principal_rule(caller_matches, expected, actual)))]
pub fn matches_binding_principal(caller_matches: bool, expected: Option<u64>, actual: u64) -> bool {
    if !caller_matches {
        return false;
    }
    match expected {
        None => true,
        Some(generation) => generation == actual,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FragmentRelease {
    Deliver,
    Defer { catch_up: bool },
}

// Rule — Defer a fragment when its runtime generation or active turn changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == live_release_rule(event_wake, released, current)))]
pub fn decide_fragment_release(
    event_wake: bool,
    released: (Option<u64>, Option<u64>),
    current: (Option<u64>, Option<u64>),
) -> FragmentRelease {
    if released.0 != current.0 || released.1 != current.1 {
        FragmentRelease::Defer {
            catch_up: event_wake,
        }
    } else {
        FragmentRelease::Deliver
    }
}

// Rule — A stored delta extends the open message at its exact byte offset and advances the delta count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_text_delta_rule(offset, content_bytes, before, after)))]
pub fn indexed_text_delta_matches(
    offset: u32,
    content_bytes: usize,
    before: (u64, u32),
    after: (u64, u32),
) -> bool {
    if after.0 <= before.0 || offset != before.1 {
        return false;
    }
    (offset as usize).checked_add(content_bytes) == Some(after.1 as usize)
}

// Rule — The observed tool must retain both its starting event and its output item ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == tool_position_rule(expected, observed)))]
pub fn indexed_tool_position_matches(expected: (u64, u64), observed: (u64, u64)) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ApprovalEvent {
    Other,
    Requested,
    Resolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalProjection {
    Keep,
    Refuse,
    ShowInbox,
    ClearInbox,
}

// Rule — External approval events require negotiation and only a reviewer can see the inbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_projection_rule(requested, review, event)))]
pub fn external_approval_projection(
    requested: bool,
    review: bool,
    event: ApprovalEvent,
) -> ApprovalProjection {
    match event {
        ApprovalEvent::Other => ApprovalProjection::Keep,
        ApprovalEvent::Requested if requested => {
            if review {
                ApprovalProjection::ShowInbox
            } else {
                ApprovalProjection::ClearInbox
            }
        }
        ApprovalEvent::Resolved if requested => ApprovalProjection::Keep,
        _ => ApprovalProjection::Refuse,
    }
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

// Rule — The ags1 wire order is incarnation, upper bound, then last delivered position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == page_coordinates_rule(parts, expected, head)))]
pub fn parse_page_coordinates(
    parts: [&str; 4],
    expected: &str,
    head: u64,
) -> Result<(u64, u64), CursorRefusal> {
    let through = parse_decimal(parts[2]);
    let after = parse_decimal(parts[3]);
    page_cursor(after, through, head, parts[1] == expected)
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
