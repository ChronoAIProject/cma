//! Exact provider relay and key-expiry observations.
use super::audit::field_matches;
use super::provider_keys::key_name_field;
use super::transport::whole_second_fraction;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_readback_spec.rs");

// Rule — A relay observation must carry the configured issuer and a Telegram relay platform.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures relay_source_rule(kind, issuer, expected, platform, matches)))]
pub fn matches_relay_source(kind: &str, issuer: &str, expected: &str, platform: &str) -> bool {
    kind == "nyxid_relay"
        && issuer == expected
        && (platform == "telegram" || platform == "telegram-new")
}

// Rule — A reported agent hash begins with the literal algorithm tag followed by its original suffix.
#[allow(
    clippy::byte_char_slices,
    reason = "Verus checks each byte of the provider literal explicitly"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures agent_hash_tag_rule(hash, end)))]
pub fn agent_hash_tag_end(hash: &str) -> Option<usize> {
    let tag: &[u8] = &[b's', b'h', b'a', b'2', b'5', b'6', b':'];
    key_name_field(hash.as_bytes(), 0, tag)
}

// Rule — A provider expiry must parse, preserve the requested instant, and add no fractional seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures observed_expiry_rule(fraction, observed, requested, matches)))]
pub fn observed_expiry_matches(
    fraction: Option<&str>,
    observed: Option<i64>,
    requested: Option<i64>,
) -> bool {
    if let Some(fraction) = fraction {
        if !whole_second_fraction(fraction.as_bytes()) {
            return false;
        }
    }
    match (observed, requested) {
        (Some(observed), Some(requested)) => observed == requested,
        _ => false,
    }
}

// Rule — A channel uses the retained credentials when the Agent hash matches and the Route key matches, with an empty observation for an absent Route key.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures channel_credentials_rule(agent, route, observed_agent, observed_route, matches),
))]
pub fn channel_credentials_match(
    agent: Option<&str>,
    route: Option<&str>,
    observed_agent: &str,
    observed_route: &str,
) -> bool {
    field_matches(agent, Some(observed_agent))
        && match route {
            Some(route) => route == observed_route,
            None => observed_route.is_empty(),
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RotationReadback {
    FinishReplacement,
    ContinueFromRetained,
    Foreign,
}

// Rule — Recover a channel using replacement credentials first, continue from retained credentials, and refuse every other channel.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures rotation_readback_rule(replacement, retained, observed_agent, observed_route, result),
))]
pub fn rotation_readback(
    replacement: (Option<&str>, Option<&str>),
    retained: (Option<&str>, Option<&str>),
    observed_agent: &str,
    observed_route: &str,
) -> RotationReadback {
    if channel_credentials_match(replacement.0, replacement.1, observed_agent, observed_route) {
        RotationReadback::FinishReplacement
    } else if channel_credentials_match(retained.0, retained.1, observed_agent, observed_route) {
        RotationReadback::ContinueFromRetained
    } else {
        RotationReadback::Foreign
    }
}
