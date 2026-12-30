use vstd::prelude::proof;

verus! {

pub open spec fn channel_history_window_rule(
    revision: u64, cursor: u64, limit: u32, result: Option<ChannelHistoryWindow>,
) -> bool {
    match result {
        None => cursor > revision || limit == 0,
        Some(window) => {
            let remaining = revision as int - cursor as int;
            let cap = limit as int + 1;
            &&& cursor <= revision && limit > 0
            &&& window.predecessor == if cursor == 0 { None } else { Some(cursor) }
            &&& window.expected as int == if remaining < cap { remaining } else { cap }
            &&& window.limit == limit
            &&& (match window.cursor_row {
                Some(i) => remaining > limit && i as int + 1 == limit,
                None => remaining <= limit,
            })
        },
    }
}

pub open spec fn decimal_cursor_prefix(bytes: Seq<u8>, width: nat) -> Option<int>
    decreases width
{
    if width > bytes.len() { None }
    else if width == 0 { Some(0) }
    else {
        let digit = bytes[width - 1];
        match decimal_cursor_prefix(bytes, (width - 1) as nat) {
            Some(prefix) if 48 <= digit <= 57 => Some(10 * prefix + digit as int - 48),
            _ => None,
        }
    }
}

pub open spec fn bounded_cursor_prefix(bytes: Seq<u8>, width: nat) -> bool {
    match decimal_cursor_prefix(bytes, width) {
        Some(value) => 0 <= value <= i64::MAX,
        None => false,
    }
}

pub open spec fn channel_history_cursor_rule(
    limit: u16, max_limit: u16, cursor: Option<&[u8]>, result: Option<u64>,
) -> bool {
    if limit == 0 || limit > max_limit {
        result is None
    } else {
        match cursor {
            None => result == Some(0u64),
            Some(bytes) => {
                let decimal = bytes@.len() > 0 && 49 <= bytes@[0] <= 57
                    && forall |width: nat| width <= bytes@.len() ==> bounded_cursor_prefix(bytes@, width);
                match result {
                    Some(revision) => decimal && 0 < revision <= i64::MAX
                        && decimal_cursor_prefix(bytes@, bytes@.len()) == Some(revision as int),
                    None => !decimal,
                }
            },
        }
    }
}

}
