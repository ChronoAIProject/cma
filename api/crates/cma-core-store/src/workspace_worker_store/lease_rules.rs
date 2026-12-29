#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseFences {
    pub staged: i64,
    pub previous: i64,
}

/// A staged work fence must fit BSON's signed integer. Its predecessor
/// is the exact fence required of the retained operation binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_fences_match(next, result)))]
pub fn lease_fences(next: u64) -> Option<LeaseFences> {
    let staged = i64::try_from(next).ok()?;
    Some(LeaseFences {
        staged,
        previous: staged - 1,
    })
}
