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

// Rule — Use the exact recorded title timestamp when present, otherwise use the creation timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures title_set_at_rule(recorded, created, selected)))]
pub fn title_set_at<'a>(recorded: Option<&'a str>, created: &'a str) -> &'a str {
    match recorded {
        Some(recorded) => recorded,
        None => created,
    }
}

// Rule — Legacy null or missing metadata defaults to user; only stored source names are recognized.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_stored_source_rule(stored, result)))]
pub fn title_stored_source(stored: Option<&str>) -> Result<Source, ()> {
    match stored {
        None => Ok(Source::User),
        Some(value) if value == "user" => Ok(Source::User),
        Some(value) if value == "generated" => Ok(Source::Generated),
        Some(value) if value == "fallback" => Ok(Source::Fallback),
        Some(_) => Err(()),
    }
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleProjection<'a> {
    Missing,
    Null,
    Text(&'a str),
}

// Rule — Legacy absence is allowed; every explicit projection must agree with the retained Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures title_projection_rule(retained, projected, matches)))]
pub fn title_projection_matches(retained: Option<&str>, projected: TitleProjection<'_>) -> bool {
    match projected {
        TitleProjection::Missing => true,
        TitleProjection::Null => retained.is_none(),
        TitleProjection::Text(projected) => {
            matches!(retained, Some(retained) if retained == projected)
        }
    }
}

// Rule — A stored title cannot coexist with a regular lease and must have its source's matching authority.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stored_title_authority_rule(source, attempted, has_lease, completed, allowed)))]
pub fn stored_title_authorized(
    source: Source,
    attempted: bool,
    has_lease: bool,
    completed: Option<ClaimMode>,
) -> bool {
    !has_lease
        && match source {
            Source::User => completed.is_none(),
            Source::Generated => attempted && matches!(completed, Some(ClaimMode::Generate)),
            Source::Fallback => attempted && completed.is_some(),
        }
}

// Rule — An Agent without a title cannot have any settled title metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures title_empty_metadata_rule(source, set_at, completed, user_token, allowed)))]
pub fn title_empty_metadata(source: bool, set_at: bool, completed: bool, user_token: bool) -> bool {
    !(source || set_at || completed || user_token)
}

// Rule — Retain the original user token only for a user title; reject tokens on automatic titles.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_user_token_rule(source, token, result)))]
pub fn title_user_token<T>(source: Option<Source>, token: Option<T>) -> Result<Option<T>, ()> {
    match (source, token) {
        (Some(Source::User), token) => Ok(token),
        (Some(_), Some(_)) => Err(()),
        _ => Ok(None),
    }
}

// Rule — Both regular and regeneration leases require a recorded attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures title_attempted_lease_rule(lease, attempted, allowed)))]
pub fn title_attempted_lease(lease: bool, attempted: bool) -> bool {
    !lease || attempted
}
