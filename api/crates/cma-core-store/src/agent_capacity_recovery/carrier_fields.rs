//! Required and optional field sets for the stored recovery carrier.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_fields_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures recovery_carrier_field_member(key, keys@, found)))]
pub fn has_field(key: &str, keys: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] keys@[i])@ != key@,
        decreases keys.len() - index
    ))]
    while index < keys.len() {
        if keys[index] == key {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(keys@[index as int]@ == key@); }
            return true;
        }
        index += 1;
    }
    false
}

/// Reject missing required keys and accept only the declared required and optional keys.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_fields_rule(observed@, required@, optional@, allowed)))]
pub fn recovery_carrier_fields_match(
    observed: &[&str],
    required: &[&str],
    optional: &[&str],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= required.len(),
            forall |i: int| 0 <= i < index ==> field_present(observed@, #[trigger] required@[i]),
        decreases required.len() - index
    ))]
    while index < required.len() {
        if observed.is_empty() || !has_field(required[index], observed) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!field_present(observed@, required@[index as int])); }
            return false;
        }
        index += 1;
    }

    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall |i: int| 0 <= i < required.len() ==> field_present(observed@, #[trigger] required@[i]),
            forall |i: int| 0 <= i < index ==> field_allowed(required@, optional@, #[trigger] observed@[i]),
        decreases observed.len() - index
    ))]
    while index < observed.len() {
        let key = observed[index];
        if (required.is_empty() || !has_field(key, required))
            && (optional.is_empty() || !has_field(key, optional))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!field_allowed(required@, optional@, observed@[index as int])); }
            return false;
        }
        index += 1;
    }
    true
}
