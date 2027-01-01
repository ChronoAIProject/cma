verus! {

pub open spec fn create_retry_delay_rule(
    attempt: u32,
    running_member_pending: bool,
    delay_ms: u64,
) -> bool {
    if running_member_pending && attempt < 12 {
        delay_ms == 250
    } else {
        &&& (delay_ms == 250) == (attempt == 0)
        &&& (delay_ms == 500) == (attempt == 1)
        &&& (delay_ms == 1_000) == (attempt == 2)
        &&& (delay_ms == 2_000) == (attempt >= 3)
    }
}

}
