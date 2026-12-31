#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_access_floor_spec.rs");

/// A live scope supersedes the grant floor, including on retained zero values.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures service_access_floor_rule(scope, last_grant, result)
))]
pub fn service_access_floor(scope: Option<u64>, last_grant: Option<u64>) -> u64 {
    match (scope, last_grant) {
        (Some(revision), _) => revision,
        (None, Some(grant)) => grant,
        (None, None) => 0,
    }
}
