//! Project private profile creation failures to their original lifecycle disposition.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_profile_refusal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleProfileStoreFailure {
    NotFound,
    Duplicate,
    Conflict,
    ReferenceUnavailable,
    Protected,
    Unavailable,
    Corrupt,
    Validation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleProfileFailure<T> {
    Forbidden,
    Conflict(T),
    Invalid(T),
    Store(LifecycleProfileStoreFailure, T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleProfileRefusal<T> {
    Forbidden,
    Conflict(T),
    Invalid(T),
    Unavailable,
}

// Rule — Preserve the original conflict or invalid detail, hiding only the unavailable Store error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_profile_refusal_rule(failure, result)))]
pub fn lifecycle_profile_refusal<T>(
    failure: LifecycleProfileFailure<T>,
) -> LifecycleProfileRefusal<T> {
    match failure {
        LifecycleProfileFailure::Forbidden => LifecycleProfileRefusal::Forbidden,
        LifecycleProfileFailure::Conflict(error) => LifecycleProfileRefusal::Conflict(error),
        LifecycleProfileFailure::Store(LifecycleProfileStoreFailure::Unavailable, _) => {
            LifecycleProfileRefusal::Unavailable
        }
        LifecycleProfileFailure::Store(_, error) | LifecycleProfileFailure::Invalid(error) => {
            LifecycleProfileRefusal::Invalid(error)
        }
    }
}
