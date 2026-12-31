//! Retry deadlines for creations waiting on browser credentials.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sign_in_wake_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WAITING_FOR_CONNECTION: &str = "waiting_for_connection";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CMA_CREDENTIALS: &str = "cma-credentials";

/// Rule — Advance only a future retry waiting solely for this owner's CMA credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    sign_in_wake_rule(owner, subject, status, services, repository_wait, retry_at, now, result)
))]
pub fn retry_after_sign_in(
    owner: &str,
    subject: &str,
    status: &str,
    services: &[&str],
    repository_wait: bool,
    retry_at: Option<i64>,
    now: i64,
) -> Option<i64> {
    let eligible = owner == subject
        && status == WAITING_FOR_CONNECTION
        && services.len() == 1
        && services[0] == CMA_CREDENTIALS
        && !repository_wait;
    match retry_at {
        Some(deadline) if eligible && now < deadline => Some(now),
        _ => retry_at,
    }
}
