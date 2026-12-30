verus! {

pub open spec fn channel_state_header_rule(
    schema: u16, revision: u64, active: usize, first_use: bool, changed: bool, result: bool,
) -> bool {
    let retained = changed && revision >= 1;
    let empty = !changed && revision == 0 && active == 0 && !first_use;
    result == (schema == 1 && revision <= i64::MAX && active <= 16 && (retained || empty))
}

pub open spec fn channel_state_flags_rule(revision: u64, active: usize, result: (bool, bool)) -> bool {
    (!result.0 <==> active == 0) && (!result.1 <==> revision == 0)
}

pub open spec fn channel_timestamp_order_rule(first: Option<u64>, last: Option<u64>, result: bool) -> bool {
    result == (exists |a: u64, b: u64| first == Some(a) && last == Some(b) && a <= b)
}

pub open spec fn channel_usage_window_order_rule(
    first: Option<Option<u64>>, last: Option<Option<u64>>, start: Option<u64>, end: Option<u64>, result: bool,
) -> bool {
    let unused = first is None && last is None;
    let within = match (first, last, start, end) {
        (Some(Some(a)), Some(Some(b)), Some(lower), Some(upper)) => lower <= a <= b <= upper,
        _ => false,
    };
    result == (unused || within)
}

}
