verus! {

pub open spec fn event_history_step_rule(sequence: u64, event: u64, last_seq: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => next == event && event as int == sequence as int + 1 && event <= last_seq,
        None => event as int != sequence as int + 1 || event > last_seq,
    }
}

pub open spec fn event_head_reached_rule(sequence: u64, head: u64, reached: bool) -> bool {
    reached <==> sequence == head
}

pub open spec fn event_page_limit_rule(limit: u16, largest: u16, valid: bool) -> bool {
    valid <==> 1 <= limit <= largest
}

pub open spec fn event_page_length_rule(after: u64, last_seq: u64, limit: u16, length: u64) -> bool {
    let available = if after < last_seq { last_seq as int - after as int } else { 0 };
    length as int == if available < limit as int { available } else { limit as int }
}

pub open spec fn event_page_row_rule(after: u64, offset: u64, sequence: u64, placed: bool) -> bool {
    placed <==> sequence as int == after as int + offset as int + 1
}

}
