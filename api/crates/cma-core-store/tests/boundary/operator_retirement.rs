use cma_core_store::sandbox_transactions::operator_retirement_rules::{
    adopted_create_rollback, create_dispatch_clear, create_guard_clear, creates_sandbox,
    operator_predecessor_clear, CreateGuardFacts, CreateRollback, GuardEvidence, MintMarker,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn only_the_expected_record_without_other_work_is_clear() {
    for unchanged in [false, true] {
        for provision in [false, true] {
            for cleanup in [false, true] {
                assert_eq!(
                    operator_predecessor_clear(unchanged, provision, cleanup),
                    (unchanged, provision, cleanup) == (true, false, false)
                );
            }
        }
    }
    assert!(creates_sandbox(MajorOpKind::ProvisionSandbox));
    assert!(creates_sandbox(MajorOpKind::ClaimPreparedSandbox));
    for other in [
        MajorOpKind::PauseSandbox,
        MajorOpKind::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage,
        MajorOpKind::RetireSandbox,
    ] {
        assert!(!creates_sandbox(other));
    }
}

fn rollback() -> CreateRollback<'static> {
    CreateRollback {
        provisioning: true,
        kind: MajorOpKind::ProvisionSandbox,
        phase: OpExecPhase::FencingRollback,
        detached_authority: true,
        dispatch_operation: Some("create-a"),
        dispatch_origin: Some(5),
        operation: "create-a",
        origin: 5,
    }
}

#[test]
fn a_rollback_adopts_only_its_own_allocation() {
    assert!(adopted_create_rollback(&rollback()));
    let changes: [fn(&mut CreateRollback<'static>); 9] = [
        |create| create.provisioning = false,
        |create| create.kind = MajorOpKind::ClaimPreparedSandbox,
        |create| create.phase = OpExecPhase::Executing,
        |create| create.detached_authority = false,
        |create| create.dispatch_operation = None,
        |create| create.dispatch_operation = Some("create-b"),
        |create| create.dispatch_origin = None,
        |create| create.dispatch_origin = Some(6),
        |create| {
            create.dispatch_origin = Some(-1);
            create.origin = u64::MAX;
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut create = rollback();
        change(&mut create);
        assert!(!adopted_create_rollback(&create), "change {index}");
    }

    assert!(!create_dispatch_clear(true, false, true));
    assert!(create_dispatch_clear(true, true, true));
    assert!(create_dispatch_clear(false, false, true));
    assert!(create_dispatch_clear(true, false, false));
}

#[test]
fn a_minted_credential_must_be_settled_or_adopted() {
    let stored = |status, prepared| GuardEvidence::Stored {
        debt_key: "debt-a",
        status,
        prepared,
    };
    let clear = |guard, marker, in_flight, managed_credential, adopted_rollback| {
        create_guard_clear(&CreateGuardFacts {
            guard,
            marker,
            in_flight,
            managed_credential,
            adopted_rollback,
        })
    };
    // Nothing was minted.
    assert!(clear(
        GuardEvidence::Missing,
        MintMarker::Absent,
        false,
        true,
        false
    ));
    assert!(clear(
        GuardEvidence::Missing,
        MintMarker::Absent,
        true,
        false,
        false
    ));
    // A running managed Create, or a recorded mint, needs its guard row.
    assert!(!clear(
        GuardEvidence::Missing,
        MintMarker::Absent,
        true,
        true,
        true
    ));
    for marker in [MintMarker::Key("debt-a"), MintMarker::Invalid] {
        assert!(!clear(GuardEvidence::Missing, marker, false, false, true));
    }
    assert!(!clear(
        GuardEvidence::Refused,
        MintMarker::Absent,
        false,
        false,
        true
    ));

    let pending = Some("guard_pending");
    let settled = Some("settled");
    for (status, prepared, marker, adopted, expected) in [
        (pending, false, MintMarker::Absent, false, true),
        (settled, false, MintMarker::Absent, false, true),
        (settled, true, MintMarker::Key("debt-a"), false, true),
        (pending, true, MintMarker::Key("debt-a"), true, true),
        (pending, true, MintMarker::Key("debt-a"), false, false),
        (settled, true, MintMarker::Key("debt-b"), true, false),
        (settled, true, MintMarker::Absent, true, false),
        (settled, false, MintMarker::Key("debt-a"), true, false),
        (settled, false, MintMarker::Invalid, true, false),
        (Some("unknown"), false, MintMarker::Absent, true, false),
        (None, false, MintMarker::Absent, true, false),
    ] {
        assert_eq!(
            clear(stored(status, prepared), marker, true, true, adopted),
            expected
        );
    }
}
