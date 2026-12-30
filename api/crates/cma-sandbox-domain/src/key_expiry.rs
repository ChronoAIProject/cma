//! Retirement may settle a finite key after its revocation-equivalent expiry window.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("key_expiry_spec.rs");

// Managed SSH certificates can last 60 minutes. The 65-minute wait also
// covers shorter delegated tokens and leaves a clock margin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const KEY_EXPIRY_WAIT_MS: i64 = 65 * 60 * 1000;

/// Both observations come from the retirement store clock. Only a bound
/// expiry for this exact key can be supplied as `Some`.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures ended == key_expiry_rule(expires_at_ms, observed_at_ms, now_ms)))]
pub fn key_expired_for_retirement(
    expires_at_ms: Option<i64>,
    observed_at_ms: i64,
    now_ms: i64,
) -> bool {
    let Some(expiry) = expires_at_ms else {
        return false;
    };
    now_ms >= observed_at_ms
        && expiry <= i64::MAX - KEY_EXPIRY_WAIT_MS
        && now_ms >= expiry + KEY_EXPIRY_WAIT_MS
}
