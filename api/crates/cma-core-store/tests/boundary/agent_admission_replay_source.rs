use cma_core_store::agent_admission_replay_source::rules::{
    replay_source_plan, retain_first, ReplayRead, ReplaySourcePlan,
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
