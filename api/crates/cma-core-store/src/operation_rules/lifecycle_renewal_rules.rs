//! Confirmation of a lifecycle renewal from exact observed postimages.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_renewal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewalCommit {
    AcknowledgedPartial,
    Unknown,
}

// Rule — An acknowledged partial renewal may have no matching rows. An unknown commit needs a confirmed renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures renewal_readback_rule(commit, confirmed, unclear, result)
))]
pub fn renewal_readback<T, E>(commit: RenewalCommit, confirmed: &[T], unclear: E) -> Result<(), E> {
    if matches!(commit, RenewalCommit::Unknown) && confirmed.is_empty() {
        Err(unclear)
    } else {
        Ok(())
    }
}
