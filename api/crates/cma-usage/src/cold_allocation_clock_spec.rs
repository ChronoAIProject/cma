verus! {
pub open spec fn logged_micros_rule(micros: u128, result: u64) -> bool {
    result as int == (micros as int) % (u64::MAX as int + 1)
}
}
