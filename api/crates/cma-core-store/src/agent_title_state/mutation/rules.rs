#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Fallback,
    Generated,
    User,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimMode {
    Generate,
    FallbackOnly,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimIdentity<'a> {
    pub holder: &'a str,
    pub token: &'a str,
    pub mode: ClaimMode,
    pub acquired_ms: i64,
    pub expires_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_claim_identity_rule(stored, requested, result)))]
pub fn claim_identity(stored: &ClaimIdentity<'_>, requested: &ClaimIdentity<'_>) -> bool {
    stored.holder == requested.holder
        && stored.token == requested.token
        && (matches!(stored.mode, ClaimMode::FallbackOnly)
            == matches!(requested.mode, ClaimMode::FallbackOnly))
        && stored.acquired_ms == requested.acquired_ms
        && stored.expires_ms == requested.expires_ms
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Effect<'a> {
    Legacy,
    Ready,
    Unresolved,
    Accepted(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Mutation<'a> {
    User,
    Automatic {
        effect: Effect<'a>,
        proposed: &'a str,
        source: Source,
        requested: ClaimIdentity<'a>,
        completion: Option<ClaimIdentity<'a>>,
        lease: Option<ClaimIdentity<'a>>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settlement {
    Proceed,
    AlreadySet,
    Automatic(bool),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_settlement_rule(existing, mutation, result)))]
pub fn settlement(existing: Option<Source>, mutation: Mutation<'_>) -> Settlement {
    let Mutation::Automatic {
        effect,
        proposed,
        source,
        requested,
        completion,
        lease,
    } = mutation
    else {
        return if existing.is_some() {
            Settlement::AlreadySet
        } else {
            Settlement::Proceed
        };
    };
    let completed = match completion {
        Some(stored) => claim_identity(&stored, &requested),
        None => false,
    };
    if matches!(existing, Some(Source::Generated | Source::User)) || completed {
        return Settlement::Automatic(completed);
    }

    let lease_matches = match lease {
        Some(stored) => claim_identity(&stored, &requested),
        None => false,
    };

    // A retained provider title can publish only its exact accepted text.
    // An unresolved effect accepts only a replacement fallback-only claim.
    let effect_permits = match effect {
        Effect::Legacy => true,
        Effect::Ready => matches!(source, Source::Fallback),
        Effect::Unresolved => {
            matches!(source, Source::Fallback) && matches!(requested.mode, ClaimMode::FallbackOnly)
        }
        Effect::Accepted(accepted) => matches!(source, Source::Generated) && accepted == proposed,
    };
    if !effect_permits
        || !lease_matches
        || (matches!(requested.mode, ClaimMode::FallbackOnly)
            && !matches!(source, Source::Fallback))
    {
        return Settlement::Automatic(false);
    }
    Settlement::Proceed
}
