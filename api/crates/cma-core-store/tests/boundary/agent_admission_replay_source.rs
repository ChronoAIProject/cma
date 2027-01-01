use cma_core_store::{
    agent_admission_replay_source::rules::{
        replay_scan, replay_source_plan, retain_first, ReplayRead, ReplaySourcePlan,
    },
    agent_log_storage::{complete_scan::IntegrityFailurePolicy, scan_telemetry::ScanCaller},
};

#[test]
fn replay_modes_keep_the_original_snapshot_policy() {
    assert_eq!(
        replay_source_plan(ReplayRead::Transaction),
        ReplaySourcePlan::Transaction
    );
    assert_eq!(
        replay_source_plan(ReplayRead::Snapshot),
        ReplaySourcePlan::SnapshotQuarantine
    );
    assert_eq!(
        replay_source_plan(ReplayRead::UncertainSnapshot),
        ReplaySourcePlan::SnapshotReportOnly
    );
}

#[test]
fn retained_initial_entry_is_never_replaced() {
    assert_eq!(
        retain_first(None, "first".to_owned()),
        Some("first".to_owned())
    );
    assert_eq!(
        retain_first(Some("first".to_owned()), "later".to_owned()),
        Some("first".to_owned())
    );
}

#[test]
fn each_plan_scans_for_its_caller() {
    for (plan, caller, snapshot, marks) in [
        (
            ReplaySourcePlan::Transaction,
            ScanCaller::CommandAdmission,
            false,
            true,
        ),
        (
            ReplaySourcePlan::SnapshotQuarantine,
            ScanCaller::CommandAdmission,
            true,
            true,
        ),
        (
            ReplaySourcePlan::SnapshotReportOnly,
            ScanCaller::UnknownCommitProof,
            true,
            false,
        ),
    ] {
        let scan = replay_scan(plan);
        assert_eq!((scan.caller, scan.snapshot), (caller, snapshot));
        assert_eq!(
            scan.failure_policy == IntegrityFailurePolicy::Quarantine,
            marks
        );
    }
}
