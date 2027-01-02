use cma_core_store::sandbox_transactions::operator_retirement_rules::{
    adopted_create_rollback, create_dispatch_clear, create_guard_clear, creates_sandbox,
    operator_predecessor_clear, CreateGuardFacts, CreateRollback, CredentialOwner, GuardEvidence,
    MintMarker, PredecessorRefusal,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use cma_core_store::sandbox_transactions::operator_retirement_rules::operator_predecessor_clear_rule;
use vstd::prelude::*;

verus! {
    pub fn only_the_expected_record_is_retired(current: u64, expected: u64) {
        let any = operator_predecessor_clear(current, expected, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, false, false, || -> (found: Result<bool, u8>) ensures found == Ok::<bool, u8>(false), { Ok(false) });
        let retiring = operator_predecessor_clear(current, current, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, false, false, || -> (found: Result<bool, u8>) ensures found == Ok::<bool, u8>(true), { Ok(true) });
        let malformed = operator_predecessor_clear(current, current, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, false, false, || -> (found: Result<bool, u8>) ensures found == Err::<bool, u8>(9u8), { Err(9u8) });
        let changed = operator_predecessor_clear(7u64, 8u64, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, false, false, || -> (found: Result<bool, u8>) requires false, { Err(9u8) });
        let provisioning = operator_predecessor_clear(current, current, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, true, false, || -> (found: Result<bool, u8>) requires false, { Err(9u8) });
        let cleaning = operator_predecessor_clear(current, current, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, false, true, || -> (found: Result<bool, u8>) requires false, { Err(9u8) });
        let ghost conflict = Err::<(), PredecessorRefusal<u8>>(PredecessorRefusal::Conflict);
        let ghost exact = (any is Ok) == (current == expected) && (current != expected ==> any == conflict)
            && retiring == conflict && malformed == Err::<(), PredecessorRefusal<u8>>(PredecessorRefusal::Unreadable(9u8))
            && changed == conflict && provisioning == conflict && cleaning == conflict;
        assert(exact); // checks operator_predecessor_clear_rule with operator_retirement_client::only_the_expected_record_is_retired in operator_retirement::only_the_expected_record_without_other_work_is_clear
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
            status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-a"), dispatch_origin: Some(5),
            operation: "create-a", origin: 5,
        });
        let other = adopted_create_rollback(&CreateRollback {
            status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-b"), dispatch_origin: Some(5),
            operation: "create-a", origin: 5,
        });
        let negative = adopted_create_rollback(&CreateRollback {
            status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-a"), dispatch_origin: Some(-1),
            operation: "create-a", origin: u64::MAX,
        });
        let settled = adopted_create_rollback(&CreateRollback {
            status: SandboxStatus::Active, kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::FencingRollback,
            detached_authority: true, dispatch_operation: Some("create-a"), dispatch_origin: Some(5),
            operation: "create-a", origin: 5,
        });
        assert("create-a"@[7] != "create-b"@[7]);
        assert(own && !other && !negative && !settled); // checks adopted_create_rollback_rule with operator_retirement_client::a_rollback_adopts_only_its_own_dispatch in operator_retirement::a_rollback_adopts_only_its_own_allocation
    }

    pub fn a_running_dispatch_is_refused_until_adopted(allocation: bool, home: bool) {
        let provisioning = SandboxStatus::Provisioning;
        let running = create_dispatch_clear(provisioning, MajorOpKind::ProvisionSandbox, false, allocation, home);
        let home_only = create_dispatch_clear(provisioning, MajorOpKind::ClaimPreparedSandbox, false, false, true);
        let adopted = create_dispatch_clear(provisioning, MajorOpKind::ProvisionSandbox, true, true, true);
        let finished = create_dispatch_clear(SandboxStatus::Active, MajorOpKind::ProvisionSandbox, false, true, true);
        let ghost exact = running == (!allocation && !home) && !home_only && adopted && finished;
        assert(exact); // checks create_dispatch_clear_rule with operator_retirement_client::a_running_dispatch_is_refused_until_adopted in operator_retirement::a_rollback_adopts_only_its_own_allocation
    }

    pub fn an_unsettled_mint_is_refused() {
        proof {
            reveal_strlit("debt-a"); reveal_strlit("debt-b");
            reveal_strlit("settled"); reveal_strlit("guard_pending");
        }
        let settled = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("settled"), prepared: true },
            marker: MintMarker::Key("debt-a"), status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::Managed, adopted_rollback: false,
        });
        let unsettled = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("guard_pending"), prepared: true },
            marker: MintMarker::Key("debt-a"), status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::Managed, adopted_rollback: false,
        });
        let adopted = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("guard_pending"), prepared: true },
            marker: MintMarker::Key("debt-a"), status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::Managed, adopted_rollback: true,
        });
        let other = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Stored { debt_key: "debt-a", status: Some("settled"), prepared: true },
            marker: MintMarker::Key("debt-b"), status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::Managed, adopted_rollback: true,
        });
        let lost = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Missing, marker: MintMarker::Absent,
            status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::Managed, adopted_rollback: true,
        });
        let never_minted = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Missing, marker: MintMarker::Absent,
            status: SandboxStatus::Active, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::ManagedConnection, adopted_rollback: false,
        });
        let supplied = create_guard_clear(&CreateGuardFacts {
            guard: GuardEvidence::Missing, marker: MintMarker::Absent,
            status: SandboxStatus::Provisioning, kind: MajorOpKind::ProvisionSandbox, credential: CredentialOwner::Provided, adopted_rollback: false,
        });
        assert("debt-a"@[5] != "debt-b"@[5]);
        assert("settled"@.len() != "guard_pending"@.len());
        assert(settled && !unsettled && adopted && !other && !lost && never_minted && supplied); // checks create_guard_clear_rule with operator_retirement_client::an_unsettled_mint_is_refused in operator_retirement::a_minted_credential_must_be_settled_or_adopted
    }

    proof fn operator_predecessor_clear_has_one_answer<P, E, F: FnOnce(P, P) -> bool, G: FnOnce() -> Result<bool, E>>(
        current: P, expected: P, same: F, provision: bool, reuse_cleanup: bool, retiring: G,
        one: Result<(), PredecessorRefusal<E>>, other: Result<(), PredecessorRefusal<E>>,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same, current, expected),
            cma_core_store::rules::answers_yes(same, current, expected) && !provision && !reuse_cleanup ==> cma_core_store::rules::answers_one_result(retiring),
            operator_predecessor_clear_rule(current, expected, same, provision, reuse_cleanup, retiring, one),
            operator_predecessor_clear_rule(current, expected, same, provision, reuse_cleanup, retiring, other),
        ensures
            one == other,
    {
        if one is Ok && other is Ok {
            assert(one->Ok_0 == other->Ok_0);
        }
    }
}
