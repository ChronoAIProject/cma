use cma_core_store::agent_capacity_recovery::carrier_nullable::{
    recovery_carrier_nullable, recovery_carrier_omittable, NullableField,
};
use vstd::prelude::*;

verus! {
    fn preserve_nullable_payload_and_refuse_bad_shape() {
        let stored = recovery_carrier_nullable(NullableField::Value(41u64));
        assert(stored == Ok(Some(41)));
        let null = recovery_carrier_nullable(NullableField::<u64>::Null);
        assert(null == Ok(None));
        let unknown = recovery_carrier_nullable(NullableField::<u64>::Invalid);
        assert(unknown == Err(())); // checks recovery_carrier_nullable_rule with carrier_nullable_client::preserve_nullable_payload_and_refuse_bad_shape in recovery_carrier_nullable::nullable_values_keep_explicit_null_only
    }

    fn omitted_optional_preserves_valid_value_and_refuses_present_null() {
        let missing = recovery_carrier_omittable::<i64>(None);
        assert(missing == Ok(None));
        let valid = recovery_carrier_omittable(Some(Some(7i64)));
        assert(valid == Ok(Some(7)));
        let null = recovery_carrier_omittable::<i64>(Some(None));
        assert(null == Err(())); // checks recovery_carrier_omittable_rule with carrier_nullable_client::omitted_optional_preserves_valid_value_and_refuses_present_null in recovery_carrier_nullable::runtime_optional_allows_only_omission_or_an_exact_typed_value
    }
}
