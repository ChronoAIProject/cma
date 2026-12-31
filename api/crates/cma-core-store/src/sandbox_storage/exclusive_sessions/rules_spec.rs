verus! {
    pub open spec fn exclusive_epoch_bson_rule(epoch: u64, stored: i64) -> bool {
        (stored as int) == if (epoch as int) <= i64::MAX { epoch as int }
            else { epoch as int - (u64::MAX as int + 1) }
    }

    pub open spec fn exclusive_stamp_millis_rule(millis: i64, clamped: u64) -> bool {
        &&& (clamped == 0) == (millis <= 0)
        &&& millis > 0 ==> (clamped as int) == (millis as int)
    }
}
