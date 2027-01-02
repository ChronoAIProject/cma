//! The retained Agent source read mode and first event selection.

use crate::agent_log_storage::{
    complete_scan::rules::IntegrityFailurePolicy, scan_telemetry::rules::ScanCaller,
};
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

/// How the ordinary log is scanned for one plan.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReplayScan {
    pub caller: ScanCaller,
    pub snapshot: bool,
    pub failure_policy: IntegrityFailurePolicy,
}

/// The proof of an uncertain commit reads the log as it is and never marks its damage.
#[cfg_attr(verus_keep_ghost, verus_spec(scan => ensures admission_replay_scan_rule(plan, scan)))]
pub fn replay_scan(plan: ReplaySourcePlan) -> ReplayScan {
    match plan {
        ReplaySourcePlan::Transaction => ReplayScan {
            caller: ScanCaller::CommandAdmission,
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        ReplaySourcePlan::SnapshotQuarantine => ReplayScan {
            caller: ScanCaller::CommandAdmission,
            snapshot: true,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        ReplaySourcePlan::SnapshotReportOnly => ReplayScan {
            caller: ScanCaller::UnknownCommitProof,
            snapshot: true,
            failure_policy: IntegrityFailurePolicy::ReportOnly,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_replay_first_rule(first, observed, result)))]
pub fn retain_first<T>(first: Option<T>, observed: T) -> Option<T> {
    match first {
        Some(first) => Some(first),
        None => Some(observed),
    }
}
