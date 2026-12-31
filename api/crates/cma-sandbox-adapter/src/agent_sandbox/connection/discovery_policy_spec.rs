verus! {

pub open spec fn next_discovery_attempt_rule(timed_out: u32, next: Option<u32>) -> bool {
    match next {
        Some(attempt) => 1 <= timed_out < 5 && attempt as int == timed_out as int + 1,
        None => timed_out == 0 || timed_out >= 5,
    }
}

}
