verus! {

pub open spec fn feedback_page_limit_rule(limit: u16, valid: bool) -> bool {
    valid <==> 1 <= limit <= 200
}

pub open spec fn feedback_page_more_rule(returned: usize, limit: u16, more: Option<bool>) -> bool {
    match more {
        Some(more) => returned <= limit + 1 && more == (returned == limit + 1),
        None => returned > limit + 1,
    }
}

pub open spec fn feedback_page_row_rule(previous: u64, sequence: u64, through: u64, valid: bool) -> bool {
    valid <==> previous < sequence <= through
}

}
