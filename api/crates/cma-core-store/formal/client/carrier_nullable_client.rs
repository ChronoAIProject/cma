use cma_core_store::agent_capacity_recovery::carrier_nullable::{
    recovery_carrier_nullable, NullableField,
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
}
