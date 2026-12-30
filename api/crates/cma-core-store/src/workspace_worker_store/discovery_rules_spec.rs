verus! {

pub open spec fn workspace_page_limit_rule(limit: u16, maximum: u16, valid: bool) -> bool {
    valid <==> 1 <= limit <= maximum
}

pub open spec fn workspace_page_continuation_rule(earlier: usize, limit: u16, last: bool) -> bool {
    last <==> earlier as int + 1 == limit as int
}

}
