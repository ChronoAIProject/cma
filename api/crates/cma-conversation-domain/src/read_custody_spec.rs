verus! {

pub open spec fn outside_approval_rule(owner: bool, interacts: bool, may: bool) -> bool {
    !may <==> !owner || !interacts
}

pub open spec fn durable_fallback_rule(owner: bool, observing: bool, falls: bool) -> bool {
    !falls <==> !owner || !observing
}

pub open spec fn row_source_rule(open: bool, complete: bool, source: RowSource) -> bool {
    &&& source is Held <==> open
    &&& source is Refuse <==> complete && !open
}

pub open spec fn window_extension_rule(kept: Option<u64>, head: u64, extends: bool) -> bool {
    !extends <==> kept is None || head <= kept->Some_0
}

pub open spec fn unbound_response_rule(bound: bool, rows: usize, valid: bool) -> bool {
    !valid <==> !bound && rows > 0
}

}
