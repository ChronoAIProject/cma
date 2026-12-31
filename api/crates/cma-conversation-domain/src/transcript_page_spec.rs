verus! {

pub open spec fn transcript_page_shape_rule(
    turn: Option<u64>, after: Option<u64>, through: Option<u64>, limit: u16, accepted: bool,
) -> bool {
    let first = turn is None && after is None && through is None;
    let continues = turn is Some && turn->Some_0 > 0 && after is Some && through is Some
        && after->Some_0 < through->Some_0;
    accepted == (0 < limit <= 32 && (first || continues))
}

pub open spec fn transcript_page_head_rule(requested: Option<u64>, source: u64, matched: bool) -> bool {
    matched == (requested is None || requested == Some(source))
}

pub open spec fn transcript_page_end_rule(before_turn: u64, after: u64, end: u64, limit: u16, through: Option<u64>) -> bool {
    match through {
        Some(last) => before_turn <= after < end && last == vstd::math::min(end as int, after + limit),
        None => !(before_turn <= after < end),
    }
}

pub open spec fn transcript_page_message_rule(before_turn: u64, after: u64, through: u64, message: u64, included: bool) -> bool {
    included == (after < message <= through || (after == before_turn && message <= before_turn && message <= through))
}

pub open spec fn transcript_page_successor_rule(
    turn: u64, through: u64, end: u64, next_turn: Option<u64>, next: Option<(u64, u64)>,
) -> bool {
    match next {
        Some((selected, position)) => if through < end {
            selected == turn && position == through
        } else {
            next_turn == Some(selected) && position == end
        },
        None => through >= end && next_turn is None,
    }
}

}
