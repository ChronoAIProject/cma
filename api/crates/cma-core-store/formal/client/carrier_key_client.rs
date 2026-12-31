use cma_core_store::agent_capacity_recovery::carrier_key::recovery_carrier_key_matches;
use cma_core_store::rules::lower_hex_rule;
use vstd::prelude::*;

verus! {
    use cma_core_store::workspace_worker_store::scoped_evidence::lease_choice::removal_prefix_matches;

    fn require_original_key_prefix_and_full_digest(key: &[u8], foreign_key: &[u8])
        requires
            removal_prefix_matches(key@, b"capacity-recovery:"@),
            lower_hex_rule(key@.skip(b"capacity-recovery:"@.len() as int), true),
            !removal_prefix_matches(foreign_key@, b"capacity-recovery:"@),
            lower_hex_rule(foreign_key@.skip(b"capacity-recovery:"@.len() as int), true),
    {
        let original = recovery_carrier_key_matches(key);
        assert(original);
        let foreign = recovery_carrier_key_matches(foreign_key);
        assert(!foreign); // checks recovery_carrier_key_rule with carrier_key_client::require_original_key_prefix_and_full_digest in recovery_carrier_key::carrier_key_requires_original_prefix_and_exact_lowercase_suffix
    }
}
