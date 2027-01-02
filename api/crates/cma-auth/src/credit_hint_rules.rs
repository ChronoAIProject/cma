//! Identity and revision checks for decoded billing standing hints.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("credit_hint_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MAX_SUBJECT_BYTES: usize = 128;

// Rule — Keep a positive revision only for the configured service and a bounded subject. A string revision must match its canonical decimal spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credit_hint_revision_rule(service, configured_service, owner, revision, spelling, result)))]
pub fn credit_hint_revision(
    service: &str,
    configured_service: &str,
    owner: &[u8],
    revision: i64,
    spelling: Option<(&str, &str)>,
) -> Option<u64> {
    let owner_bytes = owner.len();
    if service != configured_service || owner_bytes == 0 || owner_bytes > MAX_SUBJECT_BYTES {
        return None;
    }
    if let Some((received, canonical)) = spelling {
        if received != canonical {
            return None;
        }
    }
    if revision > 0 {
        Some(revision as u64)
    } else {
        None
    }
}

// Rule — Keep the advisory episode only when it is positive, at most the standing revision, and has canonical decimal spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credit_hint_episode_rule(revision, episode, received, canonical, result)))]
pub fn credit_hint_episode(
    revision: u64,
    episode: u64,
    received: &str,
    canonical: &str,
) -> Option<u64> {
    if episode > 0 && episode <= revision && received == canonical {
        Some(episode)
    } else {
        None
    }
}

// Rule — Install the supplied credit route and retain the original Guild sink exactly when Guild notices are enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures credit_hint_routes_rule(*old(guild_sink), *final(guild_sink), *final(credit_route), supplied, guild_notices_enabled)))]
pub fn install_credit_hint_routes<GuildSink, CreditRoute>(
    guild_sink: &mut Option<GuildSink>,
    credit_route: &mut Option<CreditRoute>,
    supplied: CreditRoute,
    guild_notices_enabled: bool,
) {
    *credit_route = Some(supplied);
    if !guild_notices_enabled {
        *guild_sink = None;
    }
}
