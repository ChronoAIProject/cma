use cma_core_store::sandbox_storage::operation_claim::{
    admits_lost_create_issuance, advance_operation_claim, incumbent_renewal_plan,
    operation_claim_admission, operation_claim_read, operation_claim_successor, ClaimAdmission,
    ClaimEpoch, ClaimLeaseRead, ClaimPolicy, IncumbentRenewal, LostIssuance,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::OpExecPhase;

#[test]
fn claim_admission_refusal_precedes_epoch_validation() {
    use ClaimAdmission::{InvalidCustody, Proceed, Superseded};
    use ClaimPolicy::{Expired, TerminatedOwner, Unclaimed};

    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "a", 4),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "a", 5),
        InvalidCustody
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "b", 4),
        InvalidCustody
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "b", 5),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "", 5),
        InvalidCustody
    ));
    assert!(matches!(
        operation_claim_admission(TerminatedOwner, "a", 4, "a", 5),
        Superseded
    ));
    assert!(matches!(
        operation_claim_admission(TerminatedOwner, "a", 4, "b", 5),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Unclaimed, "a", 4, "b", 3),
        Superseded
    ));
    assert!(matches!(
        operation_claim_admission(Unclaimed, "unclaimed", 4, "b", 5),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Unclaimed, "unclaimed", 4, "unclaimed", 4),
        Superseded
    ));
}

#[test]
fn claim_reads_exact_expiry_and_checks_only_terminated_member() {
    let expired = operation_claim_read(ClaimPolicy::Expired, "a", OpExecPhase::Executing, 40, 80);
    assert_eq!(expired.terminated_member, None);
    assert_eq!(expired.phase, OpExecPhase::Executing);
    assert!(!expired.require_live_lease);
    assert_eq!(expired.retry_due_at, 80);
    assert!(matches!(
        expired.lease,
        ClaimLeaseRead::Expired {
            observed: 40,
            at_most: 80
        }
    ));

    let terminated = operation_claim_read(
        ClaimPolicy::TerminatedOwner,
        "a",
        OpExecPhase::FencingRollback,
        40,
        80,
    );
    assert_eq!(terminated.terminated_member, Some("a"));
    assert_eq!(terminated.phase, OpExecPhase::FencingRollback);
    assert!(!terminated.require_live_lease);
    assert_eq!(terminated.retry_due_at, 80);
    assert!(matches!(terminated.lease, ClaimLeaseRead::Exact(40)));

    let unclaimed = operation_claim_read(
        ClaimPolicy::Unclaimed,
        "unclaimed",
        OpExecPhase::Executing,
        90,
        80,
    );
    assert_eq!(unclaimed.terminated_member, None);
    assert!(matches!(unclaimed.lease, ClaimLeaseRead::Exact(90)));
}

#[test]
fn claim_successor_keeps_missing_epoch_and_floors_only_replacement() {
    let missing = operation_claim_successor("a", 0, "b", 1);
    assert_eq!(missing.replacement, Some("b"));
    assert!(matches!(missing.epoch, ClaimEpoch::Exact(0)));

    let incumbent = operation_claim_successor("a", 4, "a", 4);
    assert_eq!(incumbent.replacement, None);
    assert!(matches!(incumbent.epoch, ClaimEpoch::Exact(4)));

    let replacement = operation_claim_successor("a", 4, "b", 5);
    assert_eq!(replacement.replacement, Some("b"));
    assert!(matches!(
        replacement.epoch,
        ClaimEpoch::AfterReservations(5)
    ));
}

#[test]
fn lost_create_issuance_checks_kind_phase_and_original_fence() {
    use LostIssuance::{Predecessor, Settled};
    use MajorOpKind::{ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox};

    let prepare =
        |kind| ActiveOpLease::successor(None, "create".into(), kind, "first".into(), 100).unwrap();
    let initial = prepare(ClaimPreparedSandbox);
    assert!(!admits_lost_create_issuance(&initial, Predecessor));
    assert!(admits_lost_create_issuance(&initial, Settled));

    let mut reclaimed = initial.take_over("second".into(), 5_100).unwrap();
    assert!(admits_lost_create_issuance(&reclaimed, Predecessor));
    assert!(admits_lost_create_issuance(&reclaimed, Settled));
    reclaimed.phase = OpExecPhase::FencingRollback;
    assert!(!admits_lost_create_issuance(&reclaimed, Predecessor));
    assert!(!admits_lost_create_issuance(&reclaimed, Settled));

    let provision = prepare(ProvisionSandbox)
        .take_over("second".into(), 5_100)
        .unwrap();
    assert!(!admits_lost_create_issuance(&provision, Predecessor));
    assert!(admits_lost_create_issuance(&provision, Settled));

    let pause = prepare(PauseSandbox);
    assert!(!admits_lost_create_issuance(&pause, Predecessor));
    assert!(!admits_lost_create_issuance(&pause, Settled));
}

#[test]
fn claim_advances_the_exact_lease_for_the_selected_owner() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

    let mut previous = ActiveOpLease::successor(
        None,
        "prepared".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "worker-a".into(),
        100,
    )
    .unwrap();
    previous.phase = OpExecPhase::FencingRollback;
    let expiry = previous.lease_until_ms;
    let advance = |previous: &ActiveOpLease, current_epoch, member: &str, epoch, now| {
        let plan = operation_claim_successor(&previous.owner_member, current_epoch, member, epoch);
        advance_operation_claim(previous, plan, now)
    };
    assert!(advance(&previous, 4, "worker-a", 4, expiry - 1).is_none());

    let same = advance(&previous, 4, "worker-a", 4, expiry).unwrap();
    assert!(matches!(same.epoch, ClaimEpoch::Exact(4)));
    assert_eq!(same.lease.owner_member, "worker-a");
    assert_eq!(same.lease.lease_until_ms, expiry + 5_000);

    let foreign = advance(&previous, 4, "worker-b", 5, expiry - 1).unwrap();
    assert!(matches!(foreign.epoch, ClaimEpoch::AfterReservations(5)));
    assert_eq!(foreign.lease.owner_member, "worker-b");
    assert_eq!(foreign.lease.lease_until_ms, expiry + 4_999);

    for successor in [same.lease, foreign.lease] {
        assert_eq!(successor.op_id, previous.op_id);
        assert_eq!(successor.op_kind, previous.op_kind);
        assert_eq!(successor.op_fence, previous.op_fence + 1);
        assert_eq!(successor.originating_fence(), previous.originating_fence());
        assert_eq!(successor.deadline_at_ms, previous.deadline_at_ms);
        assert_eq!(successor.phase, OpExecPhase::FencingRollback);
    }

    let missing = advance(&previous, 0, "worker-b", 5, expiry).unwrap();
    assert!(matches!(missing.epoch, ClaimEpoch::Exact(0)));
    assert!(advance(&previous, 4, "", 5, expiry).is_none());
    previous.op_fence = i64::MAX as u64;
    assert!(advance(&previous, 4, "worker-b", 5, expiry).is_none());
}

#[test]
fn incumbent_renewal_checks_live_expiry_and_the_executing_deadline() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use IncumbentRenewal::{AtDeadline, Extend, Mismatch};

    let mut lease = ActiveOpLease::successor(
        None,
        "prepare".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "worker".into(),
        100,
    )
    .unwrap();
    lease.deadline_at_ms = 5_150;
    assert_eq!(incumbent_renewal_plan(&lease, 99), Mismatch);
    assert_eq!(incumbent_renewal_plan(&lease, 100), AtDeadline);
    assert_eq!(incumbent_renewal_plan(&lease, 149), Extend(5_149));
    assert_eq!(incumbent_renewal_plan(&lease, 150), Extend(5_150));
    assert_eq!(incumbent_renewal_plan(&lease, 151), Extend(5_150));
    assert_eq!(incumbent_renewal_plan(&lease, 5_100), Mismatch);

    lease.lease_until_ms = 5_150;
    assert_eq!(incumbent_renewal_plan(&lease, 200), AtDeadline);
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(incumbent_renewal_plan(&lease, 200), Extend(5_200));
    lease.lease_until_ms = i64::MAX;
    assert_eq!(incumbent_renewal_plan(&lease, i64::MAX - 4_999), Mismatch);
}

#[test]
fn incumbent_renewal_readback_requires_the_written_expiry_and_exact_claim() {
    use cma_core_store::sandbox_storage::operation_claim::incumbent_renewal_readback_matches;
    use cma_operation_runner::receiver::{
        ReceiverClaim, ReceiverIdentity, ReceiverQuiescence, ReceiverResource,
    };

    let prior = ActiveOpLease::successor(
        None,
        "op-1".into(),
        MajorOpKind::ReviveSandbox,
        "worker".into(),
        100,
    )
    .unwrap();
    let exact = prior.renew(200).unwrap();
    let later = prior.renew(201).unwrap();
    let bound = ReceiverClaim {
        sandbox: "sbx-a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-a",
            boot: "boot-a",
            home: "home-a",
        }),
        lease: &prior,
        epoch: 41,
        generation: 3,
        attempt: 8,
    };
    let observed = ReceiverClaim {
        lease: &exact,
        ..bound
    };
    assert!(incumbent_renewal_readback_matches(bound, observed, 5_200));
    assert!(incumbent_renewal_readback_matches(
        bound,
        ReceiverClaim {
            lease: &later,
            ..bound
        },
        5_200,
    ));
    for rejected in [
        bound,
        ReceiverClaim {
            sandbox: "sbx-b",
            ..observed
        },
        ReceiverClaim {
            resource: ReceiverResource::Workspace("ws-a"),
            ..observed
        },
        ReceiverClaim {
            epoch: 42,
            ..observed
        },
        ReceiverClaim {
            attempt: 9,
            ..observed
        },
        ReceiverClaim {
            generation: 4,
            ..observed
        },
        ReceiverClaim {
            target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
                runtime: "runtime-a",
                boot: "boot-b",
                home: "home-a",
            }),
            ..observed
        },
    ] {
        assert!(!incumbent_renewal_readback_matches(bound, rejected, 5_200));
    }
    let mut wrong_lease = exact.clone();
    wrong_lease.op_fence += 1;
    assert!(!incumbent_renewal_readback_matches(
        bound,
        ReceiverClaim {
            lease: &wrong_lease,
            ..observed
        },
        5_200,
    ));
    wrong_lease.op_fence -= 1;
    wrong_lease.deadline_at_ms += 1;
    assert!(!incumbent_renewal_readback_matches(
        bound,
        ReceiverClaim {
            lease: &wrong_lease,
            ..observed
        },
        5_200,
    ));
}

#[test]
fn displaced_lease_release_preserves_the_ordered_predecessor_phases() {
    use cma_core_store::sandbox_storage::operation_claim::displaced_lease_release_phases;
    use cma_operation_runner::receiver::ReceiverResource::{Agent, Sandbox, Workspace};

    let mut lease = ActiveOpLease::successor(
        None,
        "op-1".into(),
        MajorOpKind::ReviveSandbox,
        "worker".into(),
        100,
    )
    .unwrap();
    assert_eq!(
        displaced_lease_release_phases(Sandbox, &lease),
        Some(&["executing", "fencing_rollback"][..])
    );
    assert_eq!(displaced_lease_release_phases(Agent("agent"), &lease), None);
    assert_eq!(
        displaced_lease_release_phases(Workspace("workspace"), &lease),
        None
    );

    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        displaced_lease_release_phases(Sandbox, &lease),
        Some(&["fencing_rollback"][..])
    );
    lease.owner_member.clear();
    assert_eq!(displaced_lease_release_phases(Sandbox, &lease), None);
}

#[test]
fn termination_lookups_require_real_member_names() {
    use cma_core_store::sandbox_storage::operation_claim::{
        claim_termination_batch, claim_termination_member,
    };

    assert!(!claim_termination_member(""));
    assert!(claim_termination_member(" "));
    assert!(claim_termination_member("am-a"));
    assert!(claim_termination_member("é"));
    assert!(claim_termination_batch(&[7u16, 2u16]));
    assert!(!claim_termination_batch(&[] as &[u16]));
    assert!(claim_termination_batch(&["am-a", "am-b"]));
    assert!(!claim_termination_batch(&[] as &[&str]));
}

#[test]
fn claim_write_uses_the_planned_epoch_and_exact_acknowledged_fence() {
    use cma_core_store::sandbox_storage::operation_claim::{
        claim_write_epoch, claim_write_fence_matches,
    };

    assert_eq!(claim_write_epoch(0), Ok(None));
    assert_eq!(claim_write_epoch(13), Ok(Some(13)));
    assert_eq!(claim_write_epoch(i64::MAX as u64), Ok(Some(i64::MAX)));
    assert_eq!(claim_write_epoch(i64::MAX as u64 + 1), Err(()));
    assert_eq!(claim_write_epoch(u64::MAX), Err(()));

    let prior = ActiveOpLease::successor(
        None,
        "verify-claim-ack".into(),
        MajorOpKind::ReviveSandbox,
        "prior".into(),
        0,
    )
    .unwrap();
    let successor = prior.take_over("next".into(), 100).unwrap();
    assert_eq!(prior.op_fence, 1);
    assert_eq!(successor.op_fence, 2);
    assert!(!claim_write_fence_matches(&successor, 1));
    assert!(claim_write_fence_matches(&successor, 2));
    assert!(!claim_write_fence_matches(&successor, 3));
}

#[test]
fn claim_commit_retains_the_successor_and_requires_authoritative_readback() {
    use cma_core_store::sandbox_storage::operation_claim::{
        claim_commit_action, claim_commit_readback, ClaimCommitAction,
    };
    use cma_kit_mongo::transactions::CommitResolution;
    use cma_operation_runner::fenced_timeout::Confirmed;

    assert!(matches!(
        claim_commit_action(CommitResolution::<&str>::Committed, "successor"),
        ClaimCommitAction::Committed("successor")
    ));
    assert!(matches!(
        claim_commit_action(CommitResolution::Unknown("original unknown"), "successor"),
        ClaimCommitAction::ReadBack {
            successor: "successor",
            error: "original unknown"
        }
    ));
    assert!(matches!(
        claim_commit_action(CommitResolution::Retry("known abort"), "successor"),
        ClaimCommitAction::Retry("known abort")
    ));
    assert!(matches!(
        claim_commit_action(CommitResolution::Failed("definite error"), "successor"),
        ClaimCommitAction::Failed("definite error")
    ));
    assert_eq!(
        claim_commit_readback("successor", Ok::<_, &str>("majority row")),
        Ok(Confirmed::Replayed("successor"))
    );
    assert_eq!(
        claim_commit_readback("successor", Err::<(), _>("readback failed")),
        Err("readback failed")
    );
}
