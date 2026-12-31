verus! {

pub open spec fn tool_confirmation_delay_rule(attempt: usize, result: Option<u64>) -> bool {
    &&& (result == Some(50)) == (attempt == 1)
    &&& (result == Some(100)) == (attempt == 2)
    &&& (result is None) == (attempt != 1 && attempt != 2)
}

pub open spec fn tool_confirmation_retry_rule(attempt: usize, unavailable: bool, result: bool) -> bool {
    result == (unavailable && (attempt == 0 || attempt == 1))
}

}
