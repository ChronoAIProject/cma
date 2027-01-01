use cma_core_store::binding_custody::{rules::*, stored_generation};
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::SandboxStatus;
use mongodb::bson::doc;
use RotationGeneration::{Captured, Inconsistent, Refused, Unreadable};

#[test]
fn a_fence_needs_the_revision_and_the_same_binding() {
    for same in [None, Some(false), Some(true)] {
        assert_eq!(binding_fence(0, same), BindingFence::Changed);
        assert_eq!(binding_fence(2, same), BindingFence::Changed);
    }
    assert_eq!(binding_fence(1, None), BindingFence::Counted);
    assert_eq!(binding_fence(1, Some(false)), BindingFence::OtherIdentity);
    assert_eq!(binding_fence(1, Some(true)), BindingFence::Held);
}

#[test]
fn only_the_own_retired_sandbox_loses_its_credentials() {
    let own = RemovedSandbox {
        sandboxes: ("sbx_1", "sbx_1"),
        owners: ("usr_1", "usr_1"),
        status: SandboxStatus::Retired,
    };
    assert!(binding_sandbox_removed(None));
    assert!(binding_sandbox_removed(Some(own)));
    for other in [
        RemovedSandbox {
            sandboxes: ("sbx_2", "sbx_1"),
            ..own
        },
        RemovedSandbox {
            owners: ("usr_2", "usr_1"),
            ..own
        },
        RemovedSandbox {
            status: SandboxStatus::Active,
            ..own
        },
        RemovedSandbox {
            status: SandboxStatus::Paused,
            ..own
        },
    ] {
        assert!(!binding_sandbox_removed(Some(other)));
    }
}

#[test]
fn a_rotation_writes_only_under_the_stored_generation() {
    let sandbox = |status, live, retained, stored| {
        rotation_generation(RotatedSandbox {
            status,
            live,
            retained,
            stored,
        })
    };
    use SandboxStatus::{Active, Paused, Retired};
    assert_eq!(sandbox(Active, Some(3), 5, Some(3)), Captured(3));
    assert_eq!(sandbox(Paused, Some(3), 5, Some(5)), Captured(5));
    assert_eq!(sandbox(Paused, None, 0, Some(0)), Captured(0));
    // The runtime is asked before the stored column.
    for stored in [None, Some(-1), Some(0)] {
        assert_eq!(sandbox(Active, None, 5, stored), Refused);
        assert_eq!(sandbox(Active, Some(0), 5, stored), Refused);
        assert_eq!(sandbox(Retired, Some(3), 5, stored), Refused);
    }
    assert_eq!(sandbox(Active, Some(3), 5, None), Unreadable);
    assert_eq!(sandbox(Active, Some(3), 5, Some(-3)), Unreadable);
    assert_eq!(sandbox(Active, Some(3), 5, Some(5)), Inconsistent);
    assert_eq!(sandbox(Paused, Some(3), 5, Some(3)), Inconsistent);
    assert_eq!(
        sandbox(Paused, None, u64::MAX, Some(i64::MAX)),
        Inconsistent
    );
}

#[test]
fn a_rotation_stands_only_when_both_writes_applied() {
    assert!(rotation_written(TransitionOutcome::Applied, None));
    assert!(rotation_written(TransitionOutcome::Applied, Some(1)));
    assert!(!rotation_written(TransitionOutcome::Applied, Some(0)));
    assert!(!rotation_written(TransitionOutcome::Applied, Some(2)));
    for refused in [TransitionOutcome::StaleFence, TransitionOutcome::Superseded] {
        for matched in [None, Some(0), Some(1)] {
            assert!(!rotation_written(refused, matched));
        }
    }
}

#[test]
fn the_guarding_column_is_a_stored_integer() {
    assert_eq!(stored_generation(&doc! {"runtime_generation": 0}), Some(0));
    assert_eq!(
        stored_generation(&doc! {"runtime_generation": 7_i64}),
        Some(7)
    );
    assert_eq!(
        stored_generation(&doc! {"runtime_generation": -1_i64}),
        Some(-1)
    );
    for other in [
        doc! {},
        doc! {"runtime_generation": [7_i64]},
        doc! {"runtime_generation": 7.0},
        doc! {"runtime_generation": null},
    ] {
        assert_eq!(stored_generation(&other), None);
    }
}

#[test]
fn only_a_confirmed_binding_commit_stands() {
    assert!(binding_commit_confirmed(&CommitResolution::<u64>::Committed));
    assert!(!binding_commit_confirmed(&CommitResolution::Retry(7)));
    assert!(!binding_commit_confirmed(&CommitResolution::Unknown(7)));
    assert!(!binding_commit_confirmed(&CommitResolution::Failed(7)));
}
