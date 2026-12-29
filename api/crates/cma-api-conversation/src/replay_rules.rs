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

    pub open spec fn event_coordinates_rule(parts: [&str; 3], expected: &str, head: u64) -> Result<u64, CursorRefusal> {
        event_cursor_rule(crate::decimal_cursor::decoded_decimal(parts@[2]), head, parts@[1]@ == expected@)
    }

    pub open spec fn cursor_shape_rule(bytes: usize, prefix_matches: bool, incarnation: Seq<u8>) -> bool {
        bytes <= 128 && prefix_matches && incarnation_rule(incarnation)
    }

    pub open spec fn incarnation_rule(bytes: Seq<u8>) -> bool {
        bytes.len() == 64 && forall|i: int| 0 <= i < bytes.len()
            ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
    }

    pub open spec fn event_query_rule(bytes: usize) -> bool {
        bytes <= 1_024
    }

    pub open spec fn query_field_rule(allowed: bool, already_seen: bool) -> bool {
        allowed && !already_seen
    }

    pub open spec fn boolean_query_rule(value: &str) -> Option<bool> {
        if value@ == "true"@ { Some(true) }
        else if value@ == "false"@ { Some(false) }
        else { None }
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

    pub open spec fn event_context_key_rule<T>(caller: EventContextCaller<T>) -> Result<T, EventContextKeyRefusal> {
        match caller {
            EventContextCaller::Binding(value) => Ok(value),
            EventContextCaller::Other => Err(EventContextKeyRefusal::BindingRequired),
            EventContextCaller::Missing => Err(EventContextKeyRefusal::Unauthenticated),
        }
    }

    pub open spec fn event_context_version_rule(envelope: u16, activity: Option<u64>) -> bool {
        envelope == 1 && activity == Some(1)
    }

    pub open spec fn response_metadata_count_rule(count: usize) -> bool {
        count <= 16
    }

    pub open spec fn response_metadata_pair_rule(key_chars: usize, value_chars: usize) -> bool {
        key_chars <= 64 && value_chars <= 512
    }

    pub open spec fn response_options_rule(stream: bool, model: bool, store: bool) -> Result<(), ResponseOptionRefusal> {
        match (stream, model, store) {
            (false, _, _) => Err(ResponseOptionRefusal::Stream),
            (true, false, _) => Err(ResponseOptionRefusal::Model),
            (true, true, false) => Err(ResponseOptionRefusal::Store),
            (true, true, true) => Ok(()),
        }
    }

    pub open spec fn model_name_rule(name: Option<&str>) -> &str {
        match name {
            Some(name) if name@.len() != 0 => name,
            _ => "deployment-default",
        }
    }

    pub open spec fn historical_model_rule<'a>(
        initial: Option<&'a str>, turn: u64, legacy_known: bool, row: ModelRow<'a>,
    ) -> ModelStep<'a> {
        match row {
            ModelRow::SettingsChanged => ModelStep::Continue { legacy_known: false },
            ModelRow::Turn { sequence, turn_sequence, model } if sequence == turn && turn_sequence == turn => {
                let name = match (model, legacy_known) {
                    (None, false) => "unknown",
                    (None, true) => model_name_rule(initial),
                    (Some(name), _) => model_name_rule(Some(name)),
                };
                ModelStep::Found(name)
            }
            _ => ModelStep::Continue { legacy_known },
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

    pub open spec fn release_check_rule(event_wake: bool, expired: bool, fragment: bool) -> ReleaseCheck {
        match (event_wake && expired, fragment) {
            (true, _) => ReleaseCheck::Expired,
            (false, true) => ReleaseCheck::Fragment,
            (false, false) => ReleaseCheck::Durable,
        }
    }

    pub open spec fn fragment_check_rule(recheck: bool, observing: bool, event_wake: bool) -> FragmentCheck {
        if recheck || observing {
            if event_wake { FragmentCheck::CurrentHeader } else { FragmentCheck::StoredHeader }
        } else {
            FragmentCheck::Standing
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

    pub open spec fn indexed_text_source_rule(ordinal: u64, finalized: u64, open: bool) -> Option<IndexedTextSource> {
        if ordinal < finalized {
            Some(IndexedTextSource::Finalized(ordinal))
        } else if ordinal == finalized && open {
            Some(IndexedTextSource::Open)
        } else {
            None
        }
    }

    pub open spec fn indexed_final_text_rule(
        content_bytes: usize, open_bytes: u32, before: (u64, u64), after: (u64, u64),
    ) -> Option<FinalText> {
        let expected_nonempty = before.1 as int + if content_bytes == 0 { 0int } else { 1int };
        if after.0 <= before.0 || after.1 as int != expected_nonempty {
            None
        } else if open_bytes == 0 {
            Some(FinalText::Standalone)
        } else if content_bytes as int == open_bytes as int {
            Some(FinalText::CloseOpen)
        } else {
            None
        }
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

    pub open spec fn launch_page_rule(rows: Seq<(bool, u64)>, after: u64, limit: u16) -> bool {
        rows.len() <= limit && forall|i: int| 0 <= i < rows.len() ==> {
            let row = #[trigger] rows[i];
            let predecessor = if i == 0 { after } else { rows[i - 1].1 };
            row.0 && row.1 > predecessor
        }
    }

    pub open spec fn launch_cursor_source_rule(header: Option<u64>, query: Option<u64>) -> u64 {
        header.unwrap_or(query.unwrap_or(0))
    }

    pub open spec fn launch_page_limit_rule(decoded: Option<u64>, maximum: u16) -> Option<u16> {
        match decoded {
            Some(n) if 1 <= n <= maximum => Some(n as u16),
            _ => None,
        }
    }

    pub open spec fn launch_id_rule(bytes: Seq<u8>) -> bool {
        5 <= bytes.len() <= 128 && bytes.take(4) == seq![b'l', b'c', b'h', b'_']
            && forall|i: int| 4 <= i < bytes.len() ==> launch_id_byte(#[trigger] bytes[i])
    }

    pub open spec fn launch_id_byte(byte: u8) -> bool {
        b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || byte == b'_' || byte == b'-'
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

// Rule — Each decoded query field must be supported and must occur exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == query_field_rule(allowed, already_seen)))]
pub fn decoded_query_field_valid(allowed: bool, already_seen: bool) -> bool {
    matches!((allowed, already_seen), (true, false))
}

// Rule — A supplied boolean query value is lower-case true or false.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == boolean_query_rule(value)))]
pub fn parse_replay_boolean(value: &str) -> Option<bool> {
    if value == "true" {
        return Some(true);
    }
    if value == "false" {
        return Some(false);
    }
    None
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
pub enum EventContextCaller<T> {
    Missing,
    Other,
    Binding(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EventContextKeyRefusal {
    Unauthenticated,
    BindingRequired,
}

// Rule — Event context uses the original authenticated binding caller and distinguishes other credentials from absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_context_key_rule(caller)))]
pub fn require_event_context_key<T>(
    caller: EventContextCaller<T>,
) -> Result<T, EventContextKeyRefusal> {
    match caller {
        EventContextCaller::Missing => Err(EventContextKeyRefusal::Unauthenticated),
        EventContextCaller::Other => Err(EventContextKeyRefusal::BindingRequired),
        EventContextCaller::Binding(value) => Ok(value),
    }
}

// Rule — Both layers of an Event Gateway event context use schema version one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_context_version_rule(envelope, activity)))]
pub fn event_context_versions_match(envelope: u16, activity: Option<u64>) -> bool {
    if envelope != 1 {
        return false;
    }
    activity == Some(1)
}

// Rule — A Responses v1 metadata object contains at most sixteen string pairs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_metadata_count_rule(count)))]
pub fn response_metadata_count_fits(count: usize) -> bool {
    count <= 16
}

// Rule — A string pair may use up to 64 key characters and 512 value characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_metadata_pair_rule(key_chars, value_chars)))]
pub fn response_metadata_pair_fits(key_chars: usize, value_chars: usize) -> bool {
    if key_chars > 64 {
        return false;
    }
    value_chars <= 512
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponseOptionRefusal {
    Stream,
    Model,
    Store,
}

// Rule — Responses v1 requires streaming and rejects an invalid model or store option in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_options_rule(stream, model, store)))]
pub fn response_options(
    stream: bool,
    model: bool,
    store: bool,
) -> Result<(), ResponseOptionRefusal> {
    if !stream {
        return Err(ResponseOptionRefusal::Stream);
    }
    if !model {
        return Err(ResponseOptionRefusal::Model);
    }
    if !store {
        return Err(ResponseOptionRefusal::Store);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ModelRow<'a> {
    SettingsChanged,
    Turn {
        sequence: u64,
        turn_sequence: u64,
        model: Option<&'a str>,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ModelStep<'a> {
    Continue { legacy_known: bool },
    Found(&'a str),
}

// Rule — Retain a stored model name and use the deployment default for a missing or empty name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == model_name_rule(name)))]
pub fn historical_model_name(name: Option<&str>) -> &str {
    if let Some(name) = name {
        if !name.is_empty() {
            return name;
        }
    }
    "deployment-default"
}

// Rule — After a settings change, a matching historical turn needs its own model to have a known name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == historical_model_rule(initial, turn, legacy_known, row)))]
pub fn historical_model_step<'a>(
    initial: Option<&'a str>,
    turn: u64,
    legacy_known: bool,
    row: ModelRow<'a>,
) -> ModelStep<'a> {
    if let ModelRow::Turn {
        sequence,
        turn_sequence,
        model,
    } = row
    {
        if sequence == turn && turn_sequence == turn {
            if model.is_some() {
                return ModelStep::Found(historical_model_name(model));
            }
            if !legacy_known {
                return ModelStep::Found("unknown");
            }
            return ModelStep::Found(historical_model_name(initial));
        }
    }
    ModelStep::Continue {
        legacy_known: legacy_known && !matches!(row, ModelRow::SettingsChanged),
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReleaseCheck {
    Expired,
    Fragment,
    Durable,
}

// Rule — An expired event-wake authorization wins over both frame release paths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_check_rule(event_wake, expired, fragment)))]
pub fn frame_release_check(event_wake: bool, expired: bool, fragment: bool) -> ReleaseCheck {
    if event_wake && expired {
        return ReleaseCheck::Expired;
    }
    if fragment {
        ReleaseCheck::Fragment
    } else {
        ReleaseCheck::Durable
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FragmentCheck {
    Standing,
    CurrentHeader,
    StoredHeader,
}

// Rule — Revalidate the header for a fresh batch or an observation, using the event-wake reader when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == fragment_check_rule(recheck, observing, event_wake)))]
pub fn fragment_release_check(recheck: bool, observing: bool, event_wake: bool) -> FragmentCheck {
    if !recheck && !observing {
        return FragmentCheck::Standing;
    }
    match event_wake {
        true => FragmentCheck::CurrentHeader,
        false => FragmentCheck::StoredHeader,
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
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedTextSource {
    Finalized(u64),
    Open,
}

// Rule — Read a finalized message below the count, or the one open message exactly at the count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_text_source_rule(ordinal, finalized, open)))]
pub fn indexed_text_source(ordinal: u64, finalized: u64, open: bool) -> Option<IndexedTextSource> {
    match ordinal.cmp(&finalized) {
        std::cmp::Ordering::Less => Some(IndexedTextSource::Finalized(ordinal)),
        std::cmp::Ordering::Equal if open => Some(IndexedTextSource::Open),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FinalText {
    Standalone,
    CloseOpen,
}

// Rule — A final message advances the counters and closes exactly the bytes already open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_final_text_rule(content_bytes, open_bytes, before, after)))]
pub fn indexed_final_text(
    content_bytes: usize,
    open_bytes: u32,
    before: (u64, u64),
    after: (u64, u64),
) -> Option<FinalText> {
    let nonempty_delta = if content_bytes == 0 { 0 } else { 1 };
    if after.0 <= before.0 || after.1.checked_sub(before.1) != Some(nonempty_delta) {
        return None;
    }
    if open_bytes == 0 {
        return Some(FinalText::Standalone);
    }
    if content_bytes == open_bytes as usize {
        return Some(FinalText::CloseOpen);
    }
    None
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

// Rule — Every row in the bounded Launch page belongs to the same Launch and advances the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_page_rule(rows@, after, limit)))]
pub fn launch_page_matches(rows: &[(bool, u64)], after: u64, limit: u16) -> bool {
    if rows.len() > usize::from(limit) {
        return false;
    }
    let mut previous = after;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len() <= limit,
            index == 0 ==> previous == after,
            index > 0 ==> previous == rows@[index as int - 1].1,
            forall|i: int| 0 <= i < index ==> {
                let row = #[trigger] rows@[i];
                row.0 && row.1 > if i == 0 { after } else { rows@[i - 1].1 }
            },
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let (same_launch, sequence) = rows[index];
        let Some(next) = launch_step(previous, same_launch, sequence) else {
            return false;
        };
        previous = next;
        index += 1;
    }
    true
}

// Rule — Resume from Last-Event-ID when supplied, otherwise the query cursor or zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_cursor_source_rule(header, query)))]
pub fn launch_cursor_source(header: Option<u64>, query: Option<u64>) -> u64 {
    match header {
        Some(position) => position,
        None => query.unwrap_or(0),
    }
}

// Rule — An explicit Launch page limit must be positive and fit within the store maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_page_limit_rule(decoded, maximum)))]
pub fn launch_page_limit(decoded: Option<u64>, maximum: u16) -> Option<u16> {
    let value = decoded?;
    if value == 0 || value > u64::from(maximum) {
        return None;
    }
    Some(value as u16)
}

// Rule — Launch replay takes an lch_ identifier with a nonempty ASCII embed-safe suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_id_rule(bytes@)))]
pub fn launch_id_fits(bytes: &[u8]) -> bool {
    if bytes.len() <= 4
        || bytes.len() > 128
        || bytes[0] != b'l'
        || bytes[1] != b'c'
        || bytes[2] != b'h'
        || bytes[3] != b'_'
    {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(bytes@.take(4) =~= seq![b'l', b'c', b'h', b'_']); }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            4 <= index <= bytes.len(),
            5 <= bytes.len() <= 128,
            bytes@.take(4) == seq![b'l', b'c', b'h', b'_'],
            forall|i: int| 4 <= i < index ==> launch_id_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-') {
            return false;
        }
        index += 1;
    }
    true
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

// Rule — The ag1 event coordinate is the decimal field immediately after its incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_coordinates_rule(parts, expected, head)))]
pub fn parse_event_coordinates(
    parts: [&str; 3],
    expected: &str,
    head: u64,
) -> Result<u64, CursorRefusal> {
    event_cursor(parse_decimal(parts[2]), head, parts[1] == expected)
}

// Rule — A cursor has a known prefix, a canonical incarnation and at most 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cursor_shape_rule(bytes, prefix_matches, incarnation@)))]
pub fn cursor_shape_matches(bytes: usize, prefix_matches: bool, incarnation: &[u8]) -> bool {
    if bytes > 128 || !prefix_matches {
        return false;
    }
    valid_incarnation(incarnation)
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
