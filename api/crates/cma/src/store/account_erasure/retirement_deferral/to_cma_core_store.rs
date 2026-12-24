//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::store) enum Removal {
    Ready,
    Deferred,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PurgeOutcome {
    Purged,
    Deferred,
}

pub(in crate::store) enum PurgeError {
    Conflict,
    Driver(mongodb::error::Error),
}

pub(in crate::store) fn purge_due(sandbox: &Sandbox, now: &str) -> bool {
    sandbox
        .purge_after
        .as_deref()
        .and_then(|deadline| DateTime::parse_rfc3339_str(deadline).ok())
        .zip(DateTime::parse_rfc3339_str(now).ok())
        .is_some_and(|(deadline, now)| deadline <= now)
}
