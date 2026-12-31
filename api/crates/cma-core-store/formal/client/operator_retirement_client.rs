use cma_core_store::sandbox_transactions::operator_retirement_rules::{
    adopted_create_rollback, create_dispatch_clear, create_guard_clear, creates_sandbox,
    operator_predecessor_clear, CreateGuardFacts, CreateRollback, GuardEvidence, MintMarker,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn only_the_expected_record_is_retired() {
        let expected = operator_predecessor_clear(true, false, false);
        let changed = operator_predecessor_clear(false, false, false);
        let provisioning = operator_predecessor_clear(true, true, false);
        let cleaning = operator_predecessor_clear(true, false, true);
        assert(expected && !changed && !provisioning && !cleaning); // checks operator_predecessor_clear_rule with operator_retirement_client::only_the_expected_record_is_retired in operator_retirement::only_the_expected_record_without_other_work_is_clear
    }

    pub fn both_create_operations_are_checked() {
        let provision = creates_sandbox(MajorOpKind::ProvisionSandbox);
        let claim = creates_sandbox(MajorOpKind::ClaimPreparedSandbox);
        let pause = creates_sandbox(MajorOpKind::PauseSandbox);
        assert(provision && claim && !pause); // checks creates_sandbox_rule with operator_retirement_client::both_create_operations_are_checked in operator_retirement::only_the_expected_record_without_other_work_is_clear
    }

    pub fn a_rollback_adopts_only_its_own_dispatch() {
        proof { reveal_strlit("create-a"); reveal_strlit("create-b"); }
        let own = adopted_create_rollback(&CreateRollback {
            provisioning: true, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-a"), dispatch_origin: Some(5),
            operation: "create-a", origin: 5,
        });
        let other = adopted_create_rollback(&CreateRollback {
            provisioning: true, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-b"), dispatch_origin: Some(5),
            operation: "create-a", origin: 5,
        });
        let negative = adopted_create_rollback(&CreateRollback {
            provisioning: true, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-a"), dispatch_origin: Some(-1),
            operation: "create-a", origin: u64::MAX,
        });
        assert("create-a"@[7] != "create-b"@[7]);
        assert(own && !other && !negative); // checks adopted_create_rollback_rule with operator_retirement_client::a_rollback_adopts_only_its_own_dispatch in operator_retirement::a_rollback_adopts_only_its_own_allocation
    }

    pub fn a_running_dispatch_is_refused_until_adopted() {
        let running = create_dispatch_clear(true, false, true);
        let adopted = create_dispatch_clear(true, true, true);
        let finished = create_dispatch_clear(false, false, true);
        let unsent = create_dispatch_clear(true, false, false);
        assert(!running && adopted && finished && unsent); // checks create_dispatch_clear_rule with operator_retirement_client::a_running_dispatch_is_refused_until_adopted in operator_retirement::a_rollback_adopts_only_its_own_allocation
    }

    pub fn an_unsettled_mint_is_refused() {
        proof {
            reveal_strlit("debt-a"); reveal_strlit("debt-b");
            reveal_strlit("settled"); reveal_strlit("guard_pending");
        }
        let settled = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("settled"), prepared: true },
            marker: MintMarker::Key("debt-a"), in_flight: true, managed_credential: true, adopted_rollback: false,
        });
        let unsettled = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("guard_pending"), prepared: true },
            marker: MintMarker::Key("debt-a"), in_flight: true, managed_credential: true, adopted_rollback: false,
        });
        let adopted = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("guard_pending"), prepared: true },
            marker: MintMarker::Key("debt-a"), in_flight: true, managed_credential: true, adopted_rollback: true,
        });
        let other = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("settled"), prepared: true },
            marker: MintMarker::Key("debt-b"), in_flight: true, managed_credential: true, adopted_rollback: true,
        });
        let lost = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Missing, marker: MintMarker::Absent,
            in_flight: true, managed_credential: true, adopted_rollback: true,
        });
        let never_minted = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Missing, marker: MintMarker::Absent,
            in_flight: false, managed_credential: true, adopted_rollback: false,
        });
        assert("debt-a"@[5] != "debt-b"@[5]);
        assert("settled"@.len() != "guard_pending"@.len());
        assert(settled && !unsettled && adopted && !other && !lost && never_minted); // checks create_guard_clear_rule with operator_retirement_client::an_unsettled_mint_is_refused in operator_retirement::a_minted_credential_must_be_settled_or_adopted
    }
}
