verus! {

pub open spec fn replay_limit_rule(limit: u16, valid: bool) -> bool {
    valid <==> 1 <= limit <= 200
}

pub open spec fn replay_count_rule(after: u64, through: u64, head: u64, limit: u16, count: Option<u16>) -> bool {
    match count {
        Some(rows) => after <= through <= head && rows == vstd::math::min(through - after, limit as int),
        None => !(after <= through <= head),
    }
}

pub open spec fn replay_suffix_rule(through: u64, limit: u16, after: u64) -> bool {
    after == vstd::math::max(through - limit, 0)
}

pub open spec fn replay_complete_rule(after: u64, count: u16, seen: u64, complete: bool) -> bool {
    complete <==> seen as int == (if after == 0 { count as int } else { count + 1 })
}

pub open spec fn replay_bytes_rule(used: usize, size: usize, fits: bool) -> bool {
    fits <==> used + size <= 4_194_304
}

pub open spec fn log_page_next_rule(last: Option<u64>, returned: usize, through: u64, limit: u16, next: Option<u64>) -> bool {
    match next {
        Some(sequence) => last == Some(sequence) && (sequence < through || returned == limit),
        None => last matches Some(sequence) ==> sequence >= through && returned != limit,
    }
}

pub open spec fn replay_turn_start_rule(turn: u64, head: u64, after: Option<u64>) -> bool {
    match after {
        Some(before) => before + 1 == turn && turn <= head,
        None => !(1 <= turn <= head),
    }
}

}
