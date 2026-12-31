//! The retained Agent source read mode and first event selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayRead {
    Transaction,
    Snapshot,
    UncertainSnapshot,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplaySourcePlan {
    Transaction,
    SnapshotQuarantine,
    SnapshotReportOnly,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures admission_replay_source_rule(read, plan)))]
pub fn replay_source_plan(read: ReplayRead) -> ReplaySourcePlan {
    match read {
        ReplayRead::Transaction => ReplaySourcePlan::Transaction,
        ReplayRead::Snapshot => ReplaySourcePlan::SnapshotQuarantine,
        ReplayRead::UncertainSnapshot => ReplaySourcePlan::SnapshotReportOnly,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_replay_first_rule(first, observed, result)))]
pub fn retain_first<T>(first: Option<T>, observed: T) -> Option<T> {
    match first {
        Some(first) => Some(first),
        None => Some(observed),
    }
}
