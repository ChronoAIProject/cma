use cma_core_store::direct_command_snapshot::rules::*;

#[test]
fn segmented_snapshot_reads_one_raw_tail_and_one_overflow_witness() {
    assert_eq!(
        row_plan(true),
        RowPlan {
            rows: 23,
            batch: 24,
            tail: Some(22)
        }
    );
    assert_eq!(
        row_plan(false),
        RowPlan {
            rows: 13,
            batch: 14,
            tail: None
        }
    );
}

#[test]
fn account_deletion_precedes_replay_and_missing_lineage() {
    let evidence = || SnapshotFacts {
        account_deletion: false,
        outer_claim: false,
        existing_command: false,
        explicit_policy: false,
        active_share: false,
        agent: true,
        worktree: true,
        workspace: true,
        sandbox: true,
    };
    assert_eq!(snapshot_admission(evidence()), Admission::Eligible);
    assert_eq!(
        snapshot_admission(SnapshotFacts {
            account_deletion: true,
            outer_claim: true,
            workspace: false,
            ..evidence()
        }),
        Admission::AccountDeletion
    );
    assert_eq!(
        snapshot_admission(SnapshotFacts {
            workspace: false,
            ..evidence()
        }),
        Admission::Fallback
    );
    assert_eq!(
        snapshot_admission(SnapshotFacts {
            active_share: true,
            ..evidence()
        }),
        Admission::Fallback
    );
    assert_eq!(
        snapshot_admission(SnapshotFacts {
            existing_command: true,
            ..evidence()
        }),
        Admission::Fallback
    );
}

#[test]
fn queue_count_refuses_malformed_nonempty_results() {
    assert_eq!(waiting(false, Some(7)), Some(7));
    assert_eq!(waiting(false, Some(-1)), None);
    assert_eq!(waiting(false, None), None);
    assert_eq!(waiting(true, None), Some(0));
    assert_eq!(waiting(false, Some(i64::MAX)), Some(i64::MAX as u64));
}
