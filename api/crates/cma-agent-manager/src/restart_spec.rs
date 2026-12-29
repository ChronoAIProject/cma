verus! {

pub open spec fn restart_delay_rule(failures: usize, backoff: u64, result: (&str, u64)) -> bool {
    (result.0@ == "restart_limited"@ && failures >= 5 && result.1 == 60)
        || (result.0@ == "backoff"@ && failures < 5 && result.1 == backoff)
}

pub open spec fn next_backoff_rule(backoff: u64, result: u64) -> bool {
    result <= 16
        && (result as int <= 2 * backoff as int)
        && (result == 16 || result as int == 2 * backoff as int)
}

}
