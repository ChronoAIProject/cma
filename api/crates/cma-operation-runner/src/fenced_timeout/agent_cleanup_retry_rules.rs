//! Receiver retry decisions shared by Agent Stop and Delete.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_cleanup_retry_rules_spec.rs");

/// The Agent captured by the receiver retry read and its current operation custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CleanupRetryRead<'a, T> {
    pub agent: T,
    pub fence: u64,
    pub lease: Option<&'a ActiveOpLease>,
}

/// The next check after reading the current Agent on a receiver failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupRetryCustody<'a, T> {
    Superseded,
    StaleFence,
    CheckMetadata { agent: T, lease: &'a ActiveOpLease },
}

/// Rule — A later writer fence wins before exact lease renewal is required for retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_retry_custody_result(admitted, current, result)))]
pub fn cleanup_retry_custody<'a, T>(
    admitted: &ActiveOpLease,
    current: Option<CleanupRetryRead<'a, T>>,
) -> CleanupRetryCustody<'a, T> {
    let Some(current) = current else {
        return CleanupRetryCustody::Superseded;
    };
    if current.fence > admitted.observe().fence {
        return CleanupRetryCustody::StaleFence;
    }
    match current.lease {
        Some(lease) if lease.renews(admitted) => CleanupRetryCustody::CheckMetadata {
            agent: current.agent,
            lease,
        },
        _ => CleanupRetryCustody::Superseded,
    }
}

/// History and custody read from an Agent for an exact cleanup retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CleanupAgentMetadata<'a> {
    pub status: AgentStatus,
    pub revision: u64,
    pub sequence: u64,
    pub fence: u64,
    pub lease: Option<&'a ActiveOpLease>,
}

/// Rule — Only still-current Stop or Delete custody permits a display/history normalization.
/// The clock sample is absent when the host cannot represent the recorded expiration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    cleanup_retry_metadata_result(claimed, current, holder, now_ns, result),
))]
pub fn cleanup_retry_metadata<'a>(
    claimed: CleanupAgentMetadata<'a>,
    current: CleanupAgentMetadata<'_>,
    holder: &str,
    now_ns: Option<i128>,
) -> Option<&'a ActiveOpLease> {
    let Some(initial) = claimed.lease else {
        return None;
    };
    let Some(live) = current.lease else {
        return None;
    };
    let Some(now_ns) = now_ns else {
        return None;
    };
    let original = initial.observe();
    let held = live.observe();
    if !matches!(original.phase, OpExecPhase::Executing)
        || !matches!(
            (claimed.status, original.kind),
            (AgentStatus::Stopping, MajorOpKind::StopAgent)
                | (AgentStatus::Deleting, MajorOpKind::DeleteAgent)
        )
        || current.revision < claimed.revision
        || current.sequence < claimed.sequence
        || held.owner != holder
        || held.fence == 0
        || held.fence != current.fence
        || held.until_ms < 0
        || now_ns >= i128::from(held.until_ms) * 1_000_000
        || !live.renews(initial)
    {
        None
    } else {
        Some(initial)
    }
}

/// Which value supplies the configured receiver retry delay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupRetryDelay {
    Configured,
    RuntimeHoldMinimum,
    StopMaximum,
}

/// Rule — Runtime hold takes precedence over the Stop retry cap, and Delete keeps its configured
/// retry delay when the receiver is available.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    cleanup_retry_delay_result(kind, runtime_hold, configured_ns, result),
))]
pub fn cleanup_retry_delay(
    kind: MajorOpKind,
    runtime_hold: bool,
    configured_ns: u128,
) -> CleanupRetryDelay {
    if runtime_hold && configured_ns < 30_000_000_000 {
        CleanupRetryDelay::RuntimeHoldMinimum
    } else if !runtime_hold
        && matches!(kind, MajorOpKind::StopAgent)
        && configured_ns > 1_000_000_000
    {
        CleanupRetryDelay::StopMaximum
    } else {
        CleanupRetryDelay::Configured
    }
}
