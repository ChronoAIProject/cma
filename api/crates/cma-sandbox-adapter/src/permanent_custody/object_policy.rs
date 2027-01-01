use super::MAX_OBJECT_BYTES;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("object_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CustodyObjectObservation<'a> {
    pub bucket: Option<&'a str>,
    pub name: Option<&'a str>,
    pub event_hold: Option<bool>,
    pub deleted_field: bool,
    pub kms_field: bool,
    pub customer_encryption_field: bool,
    pub size: Option<u64>,
    pub generation: Option<u64>,
}

// Rule — A retained object must have the original custody identity and hold,
// an observed positive generation, and no deletion or encryption field.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures custody_object_rule(observed, bucket, name, size, admitted)
))]
pub fn custody_object_allowed(
    observed: CustodyObjectObservation<'_>,
    bucket: &str,
    name: &str,
    size: u64,
) -> bool {
    let (Some(observed_bucket), Some(observed_name)) = (observed.bucket, observed.name) else {
        return false;
    };
    observed_bucket == bucket
        && observed_name == name
        && observed.event_hold == Some(true)
        && !observed.deleted_field
        && !observed.kms_field
        && !observed.customer_encryption_field
        && observed.size == Some(size)
        && matches!(observed.generation, Some(generation) if generation > 0)
        && size <= MAX_OBJECT_BYTES as u64
}
