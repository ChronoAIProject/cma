//! Select the credential eligible for fresh verification after a publication change.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_session_retry_spec.rs");

/// The original browser login has already been checked. Retry its unchanged
/// credential or a strictly newer credential of the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures publication_retry_result(
    previous_generation, current_generation, exact_custody, usable_owner_credential, allowed,
)))]
pub(super) fn may_reverify_publication(
    previous_generation: u64,
    current_generation: u64,
    exact_custody: bool,
    usable_owner_credential: bool,
) -> bool {
    if !usable_owner_credential {
        return false;
    }
    if current_generation == previous_generation {
        return exact_custody;
    }
    current_generation > previous_generation
}
