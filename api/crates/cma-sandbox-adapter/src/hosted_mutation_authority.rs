//! Authority checks shared by Hosted runtime mutations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("hosted_mutation_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MutationOrigin<T> {
    Missing,
    Invalid,
    Receiver(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedTarget<T> {
    Changed,
    NoHome,
    VerifyHome(T),
}

/// Rule — Require the original receiver and a positive originating fence no higher than the current authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_origin_rule(provenance, authority, result)))]
pub fn mutation_origin<T>(provenance: Option<(u64, T)>, authority: u64) -> MutationOrigin<T> {
    match provenance {
        None => MutationOrigin::Missing,
        Some((origin, receiver)) => {
            if origin == 0 || origin > authority {
                MutationOrigin::Invalid
            } else {
                MutationOrigin::Receiver(receiver)
            }
        }
    }
}

/// Rule — Compare the retained Sandbox and generation before choosing whether to read the original Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_target_rule(expected, observed, home, result)))]
pub fn retained_target<T>(
    expected: (&str, u64),
    observed: (&str, u64),
    home: Option<T>,
) -> RetainedTarget<T> {
    if expected.0 != observed.0 || expected.1 != observed.1 {
        return RetainedTarget::Changed;
    }
    match home {
        Some(home) => RetainedTarget::VerifyHome(home),
        None => RetainedTarget::NoHome,
    }
}

/// Rule — Require the exact Home identity returned by the retained attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_home_rule(expected, observed, result)))]
pub fn retained_home_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

/// Rule — Require the receipt to echo both the original authority fence and operation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_receipt_rule(expected, observed, result)))]
pub fn mutation_receipt_matches(expected: (u64, &str), observed: (u64, &str)) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}
