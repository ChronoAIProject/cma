use cma_core_store::agent_capacity_recovery::carrier_fields::{
    has_field, recovery_carrier_fields_match, recovery_carrier_fields_rule,
};
use vstd::prelude::*;

verus! {
    fn retain_required_and_optional_fields(
        observed: &[&str], required: &[&str], optional: &[&str],
    ) {
        let allowed = recovery_carrier_fields_match(observed, required, optional);
        assert(recovery_carrier_fields_rule(observed@, required@, optional@, allowed));
        let keys = ["work", "extension"];
        let required = ["work"];
        let optional = ["lease"];
        proof { reveal_strlit("work"); reveal_strlit("extension"); reveal_strlit("lease"); }
        let unknown = recovery_carrier_fields_match(&keys, &required, &optional);
        assert(!unknown); // checks recovery_carrier_fields_rule with carrier_fields_client::retain_required_and_optional_fields in recovery_carrier_fields::carrier_fields_refuse_missing_and_unknown_keys
    }

    fn validate_membership() {
        let exact = has_field("work", &["work"]);
        assert(exact);
        let absent = has_field("work", &[]);
        assert(!absent); // checks recovery_carrier_field_member with carrier_fields_client::validate_membership in recovery_carrier_fields::carrier_fields_refuse_missing_and_unknown_keys
    }
}
