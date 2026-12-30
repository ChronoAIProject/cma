use cma_core_store::retained_provider_readback::rules::{
    retained_provider_counters_match, StoredCounter,
};
use vstd::prelude::*;

verus! {
    pub fn check_retained_provider_counter_binding(
        attempt: StoredCounter,
        generation: StoredCounter,
        expected_attempt: u32,
        expected_generation: u64,
    ) {
        let accepted = retained_provider_counters_match(
            attempt, generation, expected_attempt, expected_generation,
        );
        let missing = retained_provider_counters_match(
            StoredCounter::Missing, StoredCounter::Signed(7), 0, 7,
        );
        let exact = retained_provider_counters_match(
            StoredCounter::Signed(2), StoredCounter::Signed(7), 2, 7,
        );
        let malformed = retained_provider_counters_match(
            StoredCounter::InvalidType, StoredCounter::Signed(7), 0, 7,
        );
        let negative = retained_provider_counters_match(
            StoredCounter::Signed(-1), StoredCounter::Signed(7), 0, 7,
        );
        let foreign_generation = retained_provider_counters_match(
            StoredCounter::Signed(2), StoredCounter::Signed(8), 2, 7,
        );
        assert((accepted ==> ((attempt is Missing && expected_attempt == 0) || (attempt matches StoredCounter::Signed(value) && value as int == expected_attempt as int)) && (generation matches StoredCounter::Signed(value) && value as int == expected_generation as int)) && missing && exact && !malformed && !negative && !foreign_generation); // checks retained_provider_counter_binding as retained_provider_readback_counters with retained_provider_readback_client::check_retained_provider_counter_binding in retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
    }
}
