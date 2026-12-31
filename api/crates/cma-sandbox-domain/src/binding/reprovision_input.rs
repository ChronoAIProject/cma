use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reprovision_input_spec.rs");

/// Preparation identifiers use 1 to 512 ASCII key bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures preparation_id_rule(value, accepted),
))]
pub fn bounded_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=512).contains(&bytes.len())
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool =>
                ensures allowed == preparation_id_byte(*byte),
            ))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-' | b':' | b'.'),
        )
}

/// Read the original whole UTC seconds as a signed preparation stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preparation_stamp_rule(at, result),
))]
pub fn unix_seconds(at: &str) -> Option<i64> {
    match seconds_from_rfc3339(at) {
        Some(seconds) => Some(seconds as i64),
        None => None,
    }
}
