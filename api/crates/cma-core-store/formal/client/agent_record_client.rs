use cma_core_store::agent_record::rules::{shard_matches, signed_mirror_matches, StoredNumber};
use vstd::prelude::*;

verus! {
    pub fn check_shard_projection(value: i64, bucket: u16) {
        let legacy = shard_matches(StoredNumber::Missing, 37);
        let exact = shard_matches(StoredNumber::Signed(37), 37);
        let stale = shard_matches(StoredNumber::Signed(38), 37);
        let null = shard_matches(StoredNumber::Null, 37);
        assert(legacy && exact && !stale && !null); // checks exact_shard_projection with agent_record_client::check_shard_projection in agent_record::historical_routing_mirrors_keep_their_exact_compatibility
        let observed = shard_matches(StoredNumber::Signed(value), bucket);
        assert(observed == (value == bucket as i64));
    }

    pub fn check_signed_mirror(value: i64, expected: i64) {
        let settled = signed_mirror_matches(StoredNumber::Null, None);
        let missing = signed_mirror_matches(StoredNumber::Missing, None);
        let current = signed_mirror_matches(StoredNumber::Signed(7), Some(7));
        let stale = signed_mirror_matches(StoredNumber::Signed(6), Some(7));
        assert(settled && !missing && current && !stale); // checks exact_signed_mirror with agent_record_client::check_signed_mirror in agent_record::query_mirrors_bind_agent_identity_and_work_custody
        let observed = signed_mirror_matches(StoredNumber::Signed(value), Some(expected));
        assert(observed == (value == expected));
    }
}
