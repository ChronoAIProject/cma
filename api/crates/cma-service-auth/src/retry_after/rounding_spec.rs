verus! {
pub open spec fn retry_delay_seconds(seconds: u64, fractional: bool, result: u64) -> bool {
    let wanted = seconds as int + if fractional { 1int } else { 0int };
    result as int == if wanted < 1 {
        1
    } else if wanted > u64::MAX as int {
        u64::MAX as int
    } else {
        wanted
    }
}
}
