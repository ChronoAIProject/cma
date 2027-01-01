#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_attempt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RestartDispatch<P> {
    Proceed { request: P, sampled_at_ms: i64 },
    Rollback,
    Superseded,
}

/// Rule — A fresh Restart can reach its provider only with its original pinned
/// request and a clock strictly before cutoff. At cutoff or later reserve rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_dispatch_route_rule(pinned, sampled, cutoff_ms, result)))]
pub fn restart_dispatch_route<P, E>(
    pinned: Option<P>,
    sampled: Result<i64, E>,
    cutoff_ms: i64,
) -> Result<RestartDispatch<P>, E> {
    let now_ms = sampled?;
    if now_ms >= cutoff_ms {
        return Ok(RestartDispatch::Rollback);
    }
    Ok(match pinned {
        Some(request) => RestartDispatch::Proceed {
            request,
            sampled_at_ms: now_ms,
        },
        None => RestartDispatch::Superseded,
    })
}
