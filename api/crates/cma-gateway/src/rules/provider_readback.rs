//! Exact provider relay and key-expiry observations.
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
