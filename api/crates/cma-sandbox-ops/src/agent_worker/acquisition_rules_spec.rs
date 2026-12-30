verus! {

pub open spec fn acquisition_delay_rule(sampled_before: bool, control: bool, previous_seconds: Option<u64>, result: u64) -> bool {
    let cap = if control { 4 } else { 30 };
    let previous = match previous_seconds {
        Some(previous) => previous as int,
        None => 0,
    };
    if !sampled_before {
        result == 0
    } else {
        let candidate = 2 * previous;
        &&& 2 <= result <= cap
        &&& result == if candidate < 2 { 2 } else if candidate > cap { cap } else { candidate }
    }
}

pub open spec fn acquisition_wait_rule(same_work: bool, before_retry: bool, result: bool) -> bool {
    result == ((same_work, before_retry) == (true, true))
}

pub open spec fn acquisition_capacity_rule(entries: usize, result: bool) -> bool {
    result == (entries >= 1024)
}

pub open spec fn acquisition_tracking_rule(present: bool, before_forget: bool, result: bool) -> bool {
    result == ((present, before_forget) == (true, true))
}

}
