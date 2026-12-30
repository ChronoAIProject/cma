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

}
