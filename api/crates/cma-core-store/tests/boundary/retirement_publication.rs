use cma_core_store::sandbox_transactions::retirement_publication::{
    retirement_readback, retirement_seal_identity, retirement_seal_released, retirement_stage,
    RetirementPostimage, RetirementSealIdentity, RetirementStage,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};

#[test]
fn only_the_current_retirement_reads_its_seal() {
    let lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::RetireSandbox,
        "worker".into(),
        0,
    )
    .unwrap();
    assert_eq!(
        retirement_stage(SandboxStatus::Retiring, Some(&lease), "operation"),
        Some((&lease, RetirementStage::CheckFinality)),
    );
    assert_eq!(
        retirement_stage(SandboxStatus::Retired, Some(&lease), "operation"),
        Some((&lease, RetirementStage::ReplayDeadline)),
    );
    assert_eq!(
        retirement_stage(SandboxStatus::Retiring, Some(&lease), "other"),
        None
    );
    assert_eq!(
        retirement_stage(SandboxStatus::Active, Some(&lease), "operation"),
        None
    );
    assert_eq!(
        retirement_stage(SandboxStatus::Retired, None, "operation"),
        None
    );
    let mut different_kind = lease;
    different_kind.op_kind = MajorOpKind::PauseSandbox;
    assert_eq!(
        retirement_stage(SandboxStatus::Retiring, Some(&different_kind), "operation"),
        None
    );
}

#[test]
fn takeover_keeps_the_original_nonzero_seal() {
    let original = RetirementSealIdentity {
        sandbox: "sandbox",
        owner: "owner",
        operation: "retire",
        fence: 2,
    };
    let mut current = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "worker".into(),
        0,
    )
    .unwrap();
    current.op_fence = 2;
    assert!(retirement_seal_identity(
        original, "sandbox", "owner", &current
    ));
    current.op_fence = 3;
    assert!(retirement_seal_identity(
        original, "sandbox", "owner", &current
    ));
    for foreign in [
        RetirementSealIdentity {
            sandbox: "foreign",
            ..original
        },
        RetirementSealIdentity {
            owner: "foreign",
            ..original
        },
        RetirementSealIdentity {
            operation: "foreign",
            ..original
        },
        RetirementSealIdentity {
            fence: 0,
            ..original
        },
        RetirementSealIdentity {
            fence: 4,
            ..original
        },
    ] {
        assert!(!retirement_seal_identity(
            foreign, "sandbox", "owner", &current
        ));
    }
    current.op_kind = MajorOpKind::PauseSandbox;
    assert!(!retirement_seal_identity(
        original, "sandbox", "owner", &current
    ));
}

#[test]
fn seal_requires_an_explicit_release_at_its_admission_fence() {
    assert!(retirement_seal_released(2, 2, Some(true)));
    assert!(!retirement_seal_released(2, 3, Some(true)));
    assert!(!retirement_seal_released(2, 2, Some(false)));
    assert!(!retirement_seal_released(2, 2, None));
}

#[test]
fn ambiguous_retirement_commit_requires_the_exact_postimage() {
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::RetireSandbox,
        "worker".into(),
        0,
    )
    .unwrap();
    let expected = RetirementPostimage {
        sandbox: "sandbox",
        owner: "owner",
        operation: "operation",
        fence: lease.op_fence,
        purge_after: "2026-12-31T00:00:00Z",
    };
    let deadline = Some(expected.purge_after);
    let status = SandboxStatus::Retired;
    assert!(retirement_readback(
        expected, "sandbox", "owner", status, deadline, &lease
    ));
    assert!(!retirement_readback(
        expected, "other", "owner", status, deadline, &lease
    ));
    assert!(!retirement_readback(
        expected, "sandbox", "other", status, deadline, &lease
    ));
    assert!(!retirement_readback(
        expected,
        "sandbox",
        "owner",
        SandboxStatus::Retiring,
        deadline,
        &lease
    ));
    assert!(!retirement_readback(
        expected, "sandbox", "owner", status, None, &lease
    ));
    assert!(!retirement_readback(
        expected,
        "sandbox",
        "owner",
        status,
        Some("another-date"),
        &lease
    ));
    lease.op_fence += 1;
    assert!(!retirement_readback(
        expected, "sandbox", "owner", status, deadline, &lease
    ));
    lease.op_fence -= 1;
    lease.op_id = "other-operation".into();
    assert!(!retirement_readback(
        expected, "sandbox", "owner", status, deadline, &lease
    ));
}
