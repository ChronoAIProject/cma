verus! {

pub open spec fn due_page_limit_rule(requested: u16, maximum: u16, limit: Option<u16>) -> bool {
    limit == if 1 <= requested <= maximum { Some(requested) } else { None::<u16> }
}

pub open spec fn due_page_start_rule(after: Option<(&str, &str)>, first: bool) -> bool {
    first <==> after is None
}

pub open spec fn due_page_end_rule(read: usize, limit: u16, last: bool) -> bool {
    last <==> read as int + 1 == limit as int
}

pub open spec fn due_page_empty_rule(after: Option<(&str, &str)>, known_empty: bool, ends: bool) -> bool {
    ends <==> known_empty && after is None
}

}
