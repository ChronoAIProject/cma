verus! {

// The stored sequence keeps the original unsigned arithmetic at its upper end.
pub open spec fn log_position_rule(last_seq: u64, offset: usize, result: u64) -> bool {
    result as int == (last_seq as int + offset as int + 1) % 0x1_0000_0000_0000_0000
}

}
