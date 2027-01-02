//! Initial controller outcomes recorded before capacity converges.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_policy_spec.rs");

/// Whether the provider cache finished its initial sync within the budget.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialSync {
    Synced,
    Deferred,
}

impl InitialSync {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_sync_label_rule(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Synced => "synced",
            Self::Deferred => "deferred",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_sync_outcome_rule(observed, result)))]
pub fn initial_sync_outcome(observed: Option<bool>) -> InitialSync {
    match observed {
        Some(true) => InitialSync::Synced,
        Some(false) | None => InitialSync::Deferred,
    }
}

/// The seed timeout and Store refusal retain distinct startup outcomes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaneSeedOutcome<E> {
    Complete,
    Unavailable(E),
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lane_seed_outcome_rule(seeded, result)))]
pub fn lane_seed_outcome<E>(seeded: Option<Result<(), E>>) -> LaneSeedOutcome<E> {
    match seeded {
        Some(Ok(())) => LaneSeedOutcome::Complete,
        Some(Err(error)) => LaneSeedOutcome::Unavailable(error),
        None => LaneSeedOutcome::TimedOut,
    }
}
