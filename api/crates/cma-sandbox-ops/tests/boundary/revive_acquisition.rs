#[test]
fn late_revive_grant_refresh_respects_the_hard_stop_and_strict_coverage() {
    use cma_sandbox_ops::revive_acquisition::{plan_late_revive_grant, ReviveGrantAction::*};
    let plan = |hard, operation, placement, retry| {
        plan_late_revive_grant(hard, operation, placement, 1_000, 2_000, retry)
    };
    assert_eq!(plan(10_000, 0, 4_000, true), Refuse);
    assert_eq!(plan(1_000, 4_000, 4_000, true), Refuse);
    assert_eq!(plan(10_000, 1_000, 4_000, false), Refuse);
    assert_eq!(plan(10_000, 1_001, 4_000, false), Admit);
    assert_eq!(plan(10_000, 2_000, 2_000, true), Admit);
    assert_eq!(plan(10_000, 4_000, 1_000, false), Refuse);
    assert_eq!(plan(10_000, 4_000, 0, true), Refuse);
    assert_eq!(
        plan(10_000, 1_500, 1_500, true),
        Refresh {
            operation: true,
            placement: true
        }
    );
    assert_eq!(
        plan(10_000, 1_500, 4_000, true),
        Refresh {
            operation: true,
            placement: false
        }
    );
    assert_eq!(
        plan(10_000, 4_000, 1_500, true),
        Refresh {
            operation: false,
            placement: true
        }
    );
}

#[test]
fn late_acquisition_requires_executing_claimed_revive() {
    use cma_sandbox_ops::revive_acquisition::admits_late_revive_acquisition;
    assert!(!admits_late_revive_acquisition(true, false, "a", "a"));
    assert!(!admits_late_revive_acquisition(false, true, "a", "a"));
    assert!(!admits_late_revive_acquisition(true, true, "a", "b"));
    assert!(admits_late_revive_acquisition(true, true, "a", "a"));
}

#[test]
fn startup_receiver_needs_executing_sandbox_and_live_coverage() {
    use cma_sandbox_ops::revive_acquisition::{
        startup_receiver_operation, startup_receiver_opt_in, STARTUP_RECEIVER_REFRESH_MS,
    };

    use cma_sandbox_domain::lease::{
        MajorOpKind::{ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox, ReviveSandbox},
        OpExecPhase::{Executing, FencingRollback},
    };

    assert_eq!(STARTUP_RECEIVER_REFRESH_MS, 4_000);
    for kind in [ProvisionSandbox, ClaimPreparedSandbox, ReviveSandbox] {
        assert!(startup_receiver_operation(true, Executing, kind));
        assert!(!startup_receiver_operation(true, FencingRollback, kind));
        assert!(!startup_receiver_operation(false, Executing, kind));
    }
    assert!(!startup_receiver_operation(true, Executing, PauseSandbox));
    assert!(!startup_receiver_opt_in(true, 3_999));
    assert!(!startup_receiver_opt_in(false, 4_000));
    assert!(startup_receiver_opt_in(true, 4_000));
}
