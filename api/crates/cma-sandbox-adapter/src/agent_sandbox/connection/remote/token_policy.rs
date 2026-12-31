use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("token_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const REFRESH_MARGIN: u64 = 60;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const RESPONSE_LIMIT: usize = 64 * 1024;

// RFC 9110 §15.3 defines success as 2xx. Google documents the instance token and Metadata-Flavor at https://docs.cloud.google.com/compute/docs/access/authenticate-workloads.
// Rule — Only successful metadata responses with the exact Google header and a bounded declared size can supply tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_reply_rule(status, flavor, length, result)))]
pub fn metadata_reply_allowed(status: u16, flavor: Option<&str>, length: Option<u64>) -> bool {
    if !(200 <= status && status <= 299) || flavor != Some("Google") {
        return false;
    }

    match length {
        Some(length) => length <= RESPONSE_LIMIT as u64,
        None => true,
    }
}

// Rule — Stop buffering before the cumulative metadata response can exceed 64 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_chunk_rule(retained, incoming, result)))]
pub fn metadata_chunk_fits(retained: usize, incoming: usize) -> bool {
    match retained.checked_add(incoming) {
        Some(length) => length <= RESPONSE_LIMIT,
        None => false,
    }
}

// Rule — Admit a bounded nonempty Bearer token with no ASCII whitespace or control and a lease longer than the refresh margin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_token_rule(kind, expires, token@, result)))]
pub fn metadata_token_allowed(kind: &str, expires: u64, token: &[u8]) -> bool {
    if kind != "Bearer"
        || metadata_refresh_delay(expires).is_none()
        || token.is_empty()
        || token.len() > 16_384
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= token.len(),
            1 <= token.len() <= 16_384,
            REFRESH_MARGIN < expires <= 86_400,
            kind@ == "Bearer"@,
            forall |i: int| 0 <= i < index ==> metadata_token_byte_allowed(#[trigger] token@[i]),
        decreases token.len() - index,
    ))]
    while index < token.len() {
        let byte = token[index];
        // ASCII whitespace outside the ASCII control range is just space.
        if byte <= b' ' || byte == 0x7f {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Fold uppercase ASCII bytes and preserve all other octets.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_ascii_fold_rule(byte, result)))]
pub fn metadata_ascii_fold(byte: u8) -> u8 {
    if b'A' <= byte && byte <= b'Z' {
        byte + (b'a' - b'A')
    } else {
        byte
    }
}

// Rule — An omitted request component matches; otherwise require equal-length bytes in the requested case mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_component_rule(received, expected, fold_ascii, result)))]
pub fn metadata_component_matches(
    received: Option<&[u8]>,
    expected: Option<&[u8]>,
    fold_ascii: bool,
) -> bool {
    let Some(received_bytes) = received else {
        return true;
    };
    let Some(expected_bytes) = expected else {
        return false;
    };
    if received_bytes.len() != expected_bytes.len() {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            received == Some(received_bytes),
            expected == Some(expected_bytes),
            index <= received_bytes.len(),
            received_bytes.len() == expected_bytes.len(),
            forall |i: int| 0 <= i < index ==>
                metadata_bytes_equal(#[trigger] received_bytes@[i], expected_bytes@[i], fold_ascii),
        decreases received_bytes.len() - index,
    ))]
    while index < received_bytes.len() {
        let left = received_bytes[index];
        let right = expected_bytes[index];
        let matches = if fold_ascii {
            metadata_ascii_fold(left) == metadata_ascii_fold(right)
        } else {
            left == right
        };
        if !matches {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!metadata_components_equal(received, expected, fold_ascii)) by {
                    if metadata_components_equal(received, expected, fold_ascii) {
                        assert(received_bytes@[index as int] == left);
                        assert(expected_bytes@[index as int] == right);
                        assert(metadata_bytes_equal(received_bytes@[index as int], expected_bytes@[index as int], fold_ascii));
                    }
                };
            }
            return false;
        }
        index += 1;
    }
    true
}

// http 1.5.0 src/uri/{authority,scheme}.rs implements ASCII-case-insensitive URI equality; the Host header is compared byte for byte.
// Rule — Refuse a mismatched URI authority, URI scheme, or explicit Host before attaching metadata credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_target_rule(
    authority, scheme, host, target_authority, target_scheme, result
)))]
pub fn metadata_target_allowed(
    authority: Option<&[u8]>,
    scheme: Option<&[u8]>,
    host: Option<&[u8]>,
    target_authority: Option<&[u8]>,
    target_scheme: Option<&[u8]>,
) -> bool {
    metadata_component_matches(authority, target_authority, true)
        && metadata_component_matches(scheme, target_scheme, true)
        && metadata_component_matches(host, target_authority, false)
}

// Rule — A token is fresh only while the observed time precedes its refresh deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_freshness_rule(observed, result)))]
pub fn metadata_token_is_fresh(observed: Ordering) -> bool {
    matches!(observed, Ordering::Less)
}

// Rule — Derive the refresh delay from a lease longer than the refresh margin and within the admitted bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_refresh_delay_rule(lease, result)))]
pub fn metadata_refresh_delay(lease: u64) -> Option<u64> {
    if REFRESH_MARGIN < lease && lease <= 86_400 {
        Some(lease - REFRESH_MARGIN)
    } else {
        None
    }
}
