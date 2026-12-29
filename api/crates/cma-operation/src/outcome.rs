//! Classify a completed effect attempt from its observed evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outcome_spec.rs");

/// Evidence supplied by the operation's caller after its effect attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    Stale,
    Discard { confirmed: bool },
    Receipt { valid: bool },
    Unavailable,
}

/// The caller's disposition for this effect attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Stale,
    Discarded,
    Complete,
    InvalidReceipt,
    Unavailable,
}

// Rule — Only confirmed discard and valid receipt evidence settle the attempt. Preserve stale authority and invalid receipt as distinct results.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outcome_result(evidence, result)))]
pub fn classify(evidence: Evidence) -> Outcome {
    match evidence {
        Evidence::Stale => Outcome::Stale,
        Evidence::Discard { confirmed: true } => Outcome::Discarded,
        Evidence::Receipt { valid: true } => Outcome::Complete,
        Evidence::Receipt { valid: false } => Outcome::InvalidReceipt,
        Evidence::Unavailable | Evidence::Discard { confirmed: false } => Outcome::Unavailable,
    }
}
