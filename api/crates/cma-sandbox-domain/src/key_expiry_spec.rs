verus! {

pub open spec fn key_expiry_rule(expires_at_ms: Option<i64>, observed_at_ms: i64, now_ms: i64) -> bool {
    match expires_at_ms {
        None => false,
        Some(expiry) => now_ms >= observed_at_ms && now_ms as int - expiry as int >= 3_900_000,
    }
}

} // verus!
