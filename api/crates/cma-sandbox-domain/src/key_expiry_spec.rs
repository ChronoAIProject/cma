verus! {

pub open spec fn expiry_ceiling_rule(
    expiry: Option<u64>, issued: Option<u64>, bound: Option<i64>,
) -> bool {
    match (expiry, issued) {
        (Some(expiry), Some(issued)) => {
            let next_second_ms = expiry as int * 1_000 + 1_000;
            match bound {
                Some(ms) => issued < expiry && ms as int == next_second_ms,
                None => issued >= expiry || next_second_ms > i64::MAX as int,
            }
        },
        _ => bound.is_none(),
    }
}

pub open spec fn key_expiry_rule(expires_at_ms: Option<i64>, observed_at_ms: i64, now_ms: i64) -> bool {
    match expires_at_ms {
        None => false,
        Some(expiry) => now_ms >= observed_at_ms && now_ms as int - expiry as int >= 3_900_000,
    }
}

} // verus!
