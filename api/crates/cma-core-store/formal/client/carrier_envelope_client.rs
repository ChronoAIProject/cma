use cma_core_store::agent_capacity_recovery::carrier_envelope::{
    recovery_carrier_format_matches, recovery_carrier_identity_matches, recovery_carrier_readable,
    recovery_carrier_size_fits,
};
use vstd::prelude::*;

verus! {
    fn bounded_carrier() {
        let at_limit = recovery_carrier_size_fits(32_768);
        assert(at_limit);
        let too_large = recovery_carrier_size_fits(32_769);
        assert(!too_large); // checks recovery_carrier_size_rule with carrier_envelope_client::bounded_carrier in recovery_carrier_envelope::carrier_size_is_bounded_by_encoded_bytes
    }

    fn signed_format_two() {
        let expected = recovery_carrier_format_matches(Some(2));
        let absent = recovery_carrier_format_matches(None);
        assert(expected && !absent);
        let old = recovery_carrier_format_matches(Some(1));
        assert(!old); // checks recovery_carrier_format_rule with carrier_envelope_client::signed_format_two in recovery_carrier_envelope::carrier_requires_the_exact_signed_format
    }

    fn exact_outer_identity() {
        proof { reveal_strlit("agent"); reveal_strlit("another"); }
        let exact = recovery_carrier_identity_matches("recovery", "agent", "recovery", "agent");
        assert(exact);
        let foreign = recovery_carrier_identity_matches("recovery", "another", "recovery", "agent");
        assert(!foreign); // checks recovery_carrier_identity_rule with carrier_envelope_client::exact_outer_identity in recovery_carrier_envelope::carrier_binds_the_exact_request_key_and_agent
    }

    fn a_carrier_needs_its_size_and_its_format() {
        let both = recovery_carrier_readable(32_768, Some(2));
        let large = recovery_carrier_readable(32_769, Some(2));
        let old = recovery_carrier_readable(32_768, Some(1));
        assert(both && !large && !old); // checks recovery_carrier_readable_rule with carrier_envelope_client::a_carrier_needs_its_size_and_its_format in recovery_carrier_envelope::a_carrier_needs_its_size_and_its_format
    }

}
