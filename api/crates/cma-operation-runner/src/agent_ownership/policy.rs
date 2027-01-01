#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Immutable for one process incarnation. Existing constructors select Legacy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MaintenancePolicy {
    #[default]
    Legacy,
    ContainFailures,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementIntent {
    Cooperative,
    Inactive,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    Released,
    Superseded { newer_epoch: u64 },
}

/// Scheduling result; a retry never carries cooperative handoff hints.
pub enum MaintenanceStep<Authority> {
    Confirmed {
        hints: Vec<std::sync::Arc<Authority>>,
        next_at: tokio::time::Instant,
    },
    RetryAt(tokio::time::Instant),
    Draining,
}
