//! Exact personal ownership of the retained recovery request.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("accepted_owner_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryOwner<'a> {
    Person(&'a str),
    Organization(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OwnerCreation<'a> {
    pub key: &'a str,
    pub fingerprint: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures accepted_recovery_owner_rule(owner, expected_subject, observed, requested, allowed)))]
pub fn accepted_recovery_owner_matches(
    owner: RecoveryOwner<'_>,
    expected_subject: &str,
    observed: OwnerCreation<'_>,
    requested: OwnerCreation<'_>,
) -> bool {
    observed.key == requested.key
        && observed.fingerprint == requested.fingerprint
        && matches!(owner, RecoveryOwner::Person(subject) if subject == expected_subject)
}
