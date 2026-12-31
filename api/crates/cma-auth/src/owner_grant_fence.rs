//! Custody requirements for publishing an owner grant observed through the provider.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_grant_fence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OwnerGrantObservation<'a> {
    pub subject: &'a str,
    pub incarnation: &'a str,
    pub generation: u64,
    pub credential: Option<OwnerGrantCredential<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OwnerGrantCredential<'a> {
    pub access_token: &'a str,
    /// Nanoseconds from the observed clock to expiry, or absence for a time in the past.
    pub remaining_nanos: Option<u128>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OwnerGrantFence<'a> {
    pub owner: &'a str,
    pub token: &'a str,
    pub incarnation: &'a str,
    pub generation: u64,
}

// Rule — Only a successful standing read reporting no erasure permits an owner grant read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_grant_standing_rule(standing, &result)))]
pub fn owner_grant_standing<E>(standing: Result<bool, E>) -> Result<bool, E> {
    match standing {
        Ok(erasing) => Ok(!erasing),
        Err(error) => Err(error),
    }
}

// Rule — A retained owner token must be live, nonblank and equal to the supplied token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == owner_grant_credential_rule(credential, expected_token)))]
pub fn owner_grant_credential_matches(
    credential: &Option<OwnerGrantCredential<'_>>,
    expected_token: &str,
) -> bool {
    match credential {
        Some(credential) => {
            crate::rules::browser_expiry_is_live(credential.remaining_nanos)
                && cma_types::nonblank(credential.access_token)
                && credential.access_token == expected_token
        }
        None => false,
    }
}

// Rule — Open a fence only for the requested owner and their exact live retained credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_grant_open_rule(owner, state, token, result)))]
pub fn open_owner_grant<'a>(
    owner: &'a str,
    state: &OwnerGrantObservation<'a>,
    token: &'a str,
) -> Option<OwnerGrantFence<'a>> {
    if state.subject != owner || !owner_grant_credential_matches(&state.credential, token) {
        return None;
    }
    Some(OwnerGrantFence {
        owner,
        token,
        incarnation: state.incarnation,
        generation: state.generation,
    })
}

// Rule — Publish the original provider value with the opening generation only if current owner
// custody still matches the exact owner, live token, sign-in incarnation and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_grant_publication_rule(fence, after, observed, result)))]
pub fn publish_owner_grant<T>(
    fence: &OwnerGrantFence<'_>,
    after: Option<&OwnerGrantObservation<'_>>,
    observed: Option<T>,
) -> Option<(T, u64)> {
    let after = after?;
    if after.subject != fence.owner
        || !owner_grant_credential_matches(&after.credential, fence.token)
        || after.incarnation != fence.incarnation
        || after.generation != fence.generation
    {
        return None;
    }
    Some((observed?, fence.generation))
}
