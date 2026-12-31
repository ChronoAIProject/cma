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
    let stored = stored.as_bytes();
    let prefix = prefix.as_bytes();
    let stream = stream.as_bytes();
    if stored.len().checked_sub(prefix.len()) != Some(stream.len()) {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost joined = prefix@ + stream@; }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= stored.len(),
            joined.len() == stored.len(),
            prefix.len() <= stored.len(),
            stored.len() == prefix.len() + stream.len(),
            joined == prefix@ + stream@,
            forall |i: int| 0 <= i < index ==> #[trigger] stored@[i] == joined[i],
        decreases stored.len() - index,
    ))]
    while index < stored.len() {
        let expected = if index < prefix.len() {
            prefix[index]
        } else {
            stream[index - prefix.len()]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(expected == joined[index as int]); }
        if stored[index] != expected {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(stored@ =~= joined); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_delivery_stream_rule(expected, retained, result)
))]
pub fn measured_delivery_stream(expected: &str, retained: &str) -> bool {
    expected == retained
}
