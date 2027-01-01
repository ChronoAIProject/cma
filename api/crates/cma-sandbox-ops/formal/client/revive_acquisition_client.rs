use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::revive_acquisition::{
    admits_late_revive_acquisition, plan_late_revive_grant, ReviveGrantAction,
};
use vstd::prelude::*;

verus! {
    pub fn check_revive_late_grant() {
        let missing_lease = plan_late_revive_grant(10_000, 0, 4_000, 1_000, 2_000, true);
        assert(missing_lease is Refuse); // checks revive_late_grant with revive_acquisition::check_revive_late_grant in revive_acquisition::late_revive_grant_refresh_respects_the_hard_stop_and_strict_coverage
        let short = plan_late_revive_grant(10_000, 1_500, 4_000, 1_000, 2_000, true);
        assert(short is Refresh);
        assert(match short {
            ReviveGrantAction::Refresh { operation, placement } => operation && !placement,
            _ => false,
        });
        let hard_stop = plan_late_revive_grant(1_000, 4_000, 4_000, 1_000, 2_000, true);
        let equality = plan_late_revive_grant(10_000, 1_000, 4_000, 1_000, 2_000, false);
        let sufficient = plan_late_revive_grant(10_000, 1_001, 4_000, 1_000, 2_000, false);
        assert(hard_stop is Refuse && equality is Refuse && sufficient is Admit);
    }

    pub fn check_revive_acquisition() {
        let rolled_back = admits_late_revive_acquisition(true, false, "a", "a");
        assert(!rolled_back); // checks revive_acquisition_rule with revive_acquisition::check_revive_acquisition in revive_acquisition::late_acquisition_requires_executing_claimed_revive
        let wrong = admits_late_revive_acquisition(true, true, "a", "b");
        let exact = admits_late_revive_acquisition(true, true, "a", "a");
        assert(!wrong && exact);
    }
}

verus! {
    pub fn check_startup_receiver_operation() {
        use cma_sandbox_ops::revive_acquisition::startup_receiver_operation;

        use MajorOpKind::{ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox, ReviveSandbox};
        use OpExecPhase::{Executing, FencingRollback};

        let rollback = startup_receiver_operation(true, FencingRollback, ReviveSandbox);
        let pause = startup_receiver_operation(true, Executing, PauseSandbox);
        let other_resource = startup_receiver_operation(false, Executing, ReviveSandbox);
        assert(!rollback && !pause && !other_resource);
        let provision = startup_receiver_operation(true, Executing, ProvisionSandbox);
        let claim = startup_receiver_operation(true, Executing, ClaimPreparedSandbox);
        let revive = startup_receiver_operation(true, Executing, ReviveSandbox);
        assert(provision && claim && revive); // checks startup_receiver_operation_rule with revive_acquisition::check_startup_receiver_operation in revive_acquisition::startup_receiver_needs_executing_sandbox_and_live_coverage
    }

    pub fn check_startup_receiver_opt_in() {
        use cma_sandbox_ops::revive_acquisition::startup_receiver_opt_in;

        let short = startup_receiver_opt_in(true, 3_999);
        let standard = startup_receiver_opt_in(false, 4_000);
        let startup = startup_receiver_opt_in(true, 4_000);
        assert(!short && !standard);
        assert(startup); // checks startup_receiver_opt_in_rule with revive_acquisition::check_startup_receiver_opt_in in revive_acquisition::startup_receiver_needs_executing_sandbox_and_live_coverage
    }
}
