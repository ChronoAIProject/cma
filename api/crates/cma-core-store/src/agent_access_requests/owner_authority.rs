use crate::rules::lower_hex_64;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_authority_spec.rs");

/// The fields of a stored credential after decoding its prefix and separators.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OwnerCredential<'a> {
    Personal(&'a str),
    Api { id: &'a [u8], expiry: Option<u64> },
    Unrecognized,
}

/// Accept direct owner authority only under a positive policy revision.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures owner_authority_matches(policy_revision, grant_revision, replay_principal, contains_control, credential, accepted)))]
pub fn owner_authority_allows(
    policy_revision: u64,
    grant_revision: Option<u64>,
    replay_principal: bool,
    contains_control: bool,
    credential: OwnerCredential<'_>,
) -> bool {
    if policy_revision == 0 || grant_revision.is_some() || replay_principal || contains_control {
        return false;
    }
    match credential {
        OwnerCredential::Personal(subject) => !subject.is_empty(),
        OwnerCredential::Api { id, expiry } => {
            lower_hex_64(id) && matches!(expiry, Some(seconds) if seconds > 0)
        }
        OwnerCredential::Unrecognized => false,
    }
}
