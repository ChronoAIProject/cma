verus! {
    pub open spec fn renewal_window_result(
        previous_ns: u128,
        candidate_ns: u128,
        runtime_expiry_ns: u128,
        grant_ns: u128,
        result: bool,
    ) -> bool {
        result == (0 < previous_ns && 0 < candidate_ns && runtime_expiry_ns < grant_ns)
    }
}
