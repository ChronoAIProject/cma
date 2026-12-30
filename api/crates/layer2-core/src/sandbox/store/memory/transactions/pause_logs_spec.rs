vstd::prelude::verus! {

pub open spec fn optional_pause_event<E>(event: Option<E>) -> Seq<E> {
    match event { Some(value) => seq![value], None => Seq::empty() }
}

pub open spec fn pause_log_order_result<E>(interrupted: Option<E>, first_message: Option<E>, status: E, logs: Seq<E>) -> bool {
    logs == (optional_pause_event(interrupted) + optional_pause_event(first_message)).push(status)
}

pub open spec fn pause_log_entry_result<E>(
    stored: u64, events: Seq<E>, i: int, entry: PauseLogEntry<E>,
) -> bool {
    0 <= i < events.len()
        && entry.sequence as int == stored as int + i + 1
        && *entry.event == events[i]
}

pub open spec fn pause_log_append_result<E>(
    stored: u64, events: Seq<E>, result: Option<PauseLogAppend<E>>,
) -> bool {
    let end = stored as int + events.len();
    match result {
        None => end > u64::MAX as int,
        Some(append) => append.last_sequence as int == end
            && append.entries@.len() == events.len()
            && forall |i: int| 0 <= i < events.len() ==>
                pause_log_entry_result(stored, events, i, #[trigger] append.entries@[i]),
    }
}

} // verus!
