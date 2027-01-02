use cma_core_store::sandbox_transactions::operation_completion_rules::{
    authority_field, rollback_admission, status_copy, supported_operator, terminal_field,
    terminal_field_root_len, terminal_operator, terminal_plan, terminal_status, terminal_update,
    RollbackRefusal, StatusCopy, TerminalGuard, TerminalOperator, TerminalUpdateRefusal,
};
use cma_operation_runner::fenced_timeout::{
    QuiescenceAuthority, QuiescenceEvidence, QuiescenceTarget,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn a_terminal_write_ends_only_the_held_phase() {
    let forward = terminal_plan(OpExecPhase::Executing, None::<u64>).unwrap();
    assert_eq!(forward.phase, OpExecPhase::Executing);
    assert_eq!(forward.guard, TerminalGuard::BeforeDeadline);
    let rollback = terminal_plan(OpExecPhase::FencingRollback, Some(31_u64)).unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.guard, TerminalGuard::Recorded(31));
    assert!(terminal_plan(OpExecPhase::Executing, Some(31_u64)).is_none());
    assert!(terminal_plan(OpExecPhase::FencingRollback, None::<u64>).is_none());
}

#[test]
fn a_rollback_needs_its_own_proof_first() {
    let evidence = QuiescenceEvidence::Allocation {
        authority: QuiescenceAuthority {
            action_key: "fixture-proof".into(),
            runtime_generation: 3,
            owner_member: "fixture-worker".into(),
            owner_epoch: 2,
        },
        target: QuiescenceTarget::Allocation {
            allocation_id: "fixture-allocation".into(),
            claim: None,
            controller: None,
        },
        late_requests_fenced: true,
        inventory_complete: true,
        surviving_pods: 0,
    };
    let pause = MajorOpKind::PauseSandbox;
    assert_eq!(
        rollback_admission(|| false, pause, Some("active"), &evidence),
        Err(RollbackRefusal::ForeignProof)
    );
    assert_eq!(
        rollback_admission(|| true, pause, Some("active"), &evidence),
        Err(RollbackRefusal::RuntimeNotRetained)
    );
    assert!(rollback_admission(|| true, pause, Some("paused"), &evidence).is_ok());
    assert!(rollback_admission(
        || true,
        MajorOpKind::UpdateSandboxImage,
        Some("active"),
        &evidence,
    )
    .is_ok());
}

#[test]
fn a_terminal_write_leaves_the_in_flight_status() {
    assert_eq!(terminal_status(None, "provisioning"), None);
    assert_eq!(terminal_status(Some("provisioning"), "provisioning"), None);
    assert_eq!(
        terminal_status(Some("failed"), "provisioning"),
        Some("failed")
    );
}

#[test]
fn a_replaced_record_keeps_its_status_inside() {
    let record = ["original", "status"];
    assert_eq!(status_copy(Some(&record)), StatusCopy::Inside(&record));
    assert_eq!(status_copy::<&[&str; 2]>(None), StatusCopy::Path);
}

#[test]
fn a_terminal_update_keeps_the_authority() {
    for operator in ["$set", "$unset", "$inc", "$addToSet", "$pull"] {
        assert!(supported_operator(operator));
    }
    assert!(!supported_operator("$push"));
    for protected in [
        "_id",
        "op_lease",
        "op_terminal_result",
        "op_committed_phase",
        "op_rollback_proof",
        "op_rollback_cause",
    ] {
        assert!(authority_field(protected));
    }
    assert!(!authority_field("op_lease_old"));
    let shape = TerminalOperator {
        name: "$rename",
        roots: None,
    };
    let authority = TerminalOperator {
        name: "$pull",
        roots: Some(vec!["record", "op_lease"]),
    };
    let operator = TerminalOperator {
        name: "$rename",
        roots: Some(vec!["_id"]),
    };
    assert_eq!(
        terminal_operator(&shape),
        Some(TerminalUpdateRefusal::Shape)
    );
    assert_eq!(
        terminal_operator(&operator),
        Some(TerminalUpdateRefusal::Operator)
    );
    assert_eq!(
        terminal_operator(&authority),
        Some(TerminalUpdateRefusal::Authority)
    );
    assert_eq!(
        terminal_update(&[authority, shape, operator]),
        Some(TerminalUpdateRefusal::Authority)
    );
}

#[test]
fn the_exact_first_dot_delimits_authority() {
    for (path, expected) in [
        ("op_lease.op_id.second", "op_lease"),
        ("op_lease", "op_lease"),
        ("op_lease.", "op_lease"),
        (".op_lease", ""),
        ("record.op_lease", "record"),
        ("", ""),
        ("状态.op_lease", "状态"),
    ] {
        let end = terminal_field_root_len(path.as_bytes());
        assert_eq!(&path[..end], expected);
    }
}

#[test]
fn terminal_field_keeps_only_the_typed_value() {
    assert_eq!(terminal_field(Some(Some("status"))), Some("status"));
    assert_eq!(terminal_field::<&str>(Some(None)), None);
    assert_eq!(terminal_field::<&str>(None), None);
}
