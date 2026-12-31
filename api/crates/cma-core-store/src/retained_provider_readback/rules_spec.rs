verus! {
    pub open spec fn retained_provider_counter_binding(
        attempt: StoredCounter,
        generation: StoredCounter,
        expected_attempt: u32,
        expected_generation: u64,
        accepted: bool,
    ) -> bool {
        let attempt_matches = (attempt is Missing && expected_attempt == 0)
            || (attempt matches StoredCounter::Signed(value)
                && value as int == expected_attempt as int);
        let generation_matches = generation matches StoredCounter::Signed(value)
            && value as int == expected_generation as int;
        accepted == (attempt_matches && generation_matches)
    }
}
