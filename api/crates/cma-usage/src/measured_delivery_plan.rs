use crate::measured_record_rules::{measured_id, measured_schema_version};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_delivery_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_cursor_rule(after, result)))]
pub fn delivery_cursor(after: &str) -> Option<&str> {
    if after.as_bytes().is_empty() {
        None
    } else {
        Some(after)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_delivery_fields_rule(version, stream, source, result)
))]
pub fn measured_delivery_fields(version: Option<i64>, stream: &str, source: &str) -> bool {
    measured_schema_version(version) && measured_id(stream) && measured_id(source)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_delivery_key_rule(stored, prefix, stream, result)
))]
pub fn measured_delivery_key(stored: &str, prefix: &str, stream: &str) -> bool {
    let stored_bytes = stored.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    let stream_bytes = stream.as_bytes();
    if stored_bytes.len().checked_sub(prefix_bytes.len()) != Some(stream_bytes.len()) {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost joined = prefix.spec_bytes() + stream.spec_bytes(); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= stored_bytes.len(),
            joined.len() == stored_bytes.len(),
            prefix_bytes.len() <= stored_bytes.len(),
            stored_bytes.len() == prefix_bytes.len() + stream_bytes.len(),
            stored_bytes@ == stored.spec_bytes(), prefix_bytes@ == prefix.spec_bytes(),
            stream_bytes@ == stream.spec_bytes(), joined == prefix_bytes@ + stream_bytes@,
            forall |i: int| 0 <= i < index ==> #[trigger] stored_bytes@[i] == joined[i],
        decreases stored_bytes.len() - index,
    ))]
    while index < stored_bytes.len() {
        let expected = if index < prefix_bytes.len() {
            prefix_bytes[index]
        } else {
            stream_bytes[index - prefix_bytes.len()]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(expected == joined[index as int]); }
        if stored_bytes[index] != expected {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(stored.spec_bytes() != joined) by {
                    if stored.spec_bytes() == joined {
                        assert(stored_bytes@[index as int] == joined[index as int]);
                    }
                }
                assert(measured_delivery_key_rule(stored, prefix, stream, false));
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(stored.spec_bytes() =~= joined); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_delivery_stream_rule(expected, retained, result)
))]
pub fn measured_delivery_stream(expected: &str, retained: &str) -> bool {
    expected == retained
}
