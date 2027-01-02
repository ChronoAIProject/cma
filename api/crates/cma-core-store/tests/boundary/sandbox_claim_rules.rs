//! Direct cases for who may claim, renew and release one held Sandbox operation.
use cma_core_store::sandbox_transactions::{
    candidate_owner_rules::{ended_members, foreign_holders, EndedMembers, ForeignHolders},
    operation_claim_rules::*,
    operation_phase_rules::{confirmed_transition, fence_refusal, missing_claim},
    phase_write_rules::*,
    receiver_incarnation_rules::{expected_receiver_epoch, EpochOutOfRange},
};
use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome, TransitionOutcome};
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    OpExecPhase,
};
use cma_types::SandboxId;
use ClaimPolicy::{Expired, TerminatedOwner, Unclaimed};
use OpExecPhase::{Executing, FencingRollback};

#[test]
fn only_another_live_holder_is_asked_for() {
    assert_eq!(foreign_holders(&[], "member-a", 40), None);
    let asked = ForeignHolders {
        shards: &[3, 9],
        statuses: ("provisioning", "pausing", "reviving", "rotating"),
        phases: ("executing", "fencing_rollback"),
        not_member: "member-a",
        live_after_ms: 40,
    };
    assert_eq!(foreign_holders(&[3, 9], "member-a", 40), Some(asked));
}

#[test]
fn no_member_is_read_without_a_name() {
    assert_eq!(ended_members::<&str>(&[]), None);
    let asked = EndedMembers {
        members: &["member-b"][..],
        ended_by: "terminated_by_incarnation",
        text_type: "string",
        expired: "expires_at",
    };
    assert_eq!(ended_members(&["member-b"]), Some(asked));
}

#[test]
fn a_policy_names_its_claimant() {
    for (policy, holder, member, admitted) in [
        (Expired, "member-a", "member-a", true),
        (Expired, "member-a", "member-b", true),
        (TerminatedOwner, "member-a", "member-b", true),
        (TerminatedOwner, "member-a", "member-a", false),
        (Unclaimed, "unclaimed", "member-a", true),
        (Unclaimed, "unclaimed", "unclaimed", false),
        (Unclaimed, "member-a", "member-b", false),
    ] {
        assert_eq!(
            claim_policy_admits(policy, holder, member),
            admitted,
            "{policy:?} {holder} {member}"
        );
    }
}

#[test]
fn a_new_member_needs_a_higher_epoch() {
    for (member, epoch, admitted) in [
        ("member-a", 3, true),
        ("member-a", 4, false),
        ("member-a", 2, false),
        ("member-b", 4, true),
        ("member-b", 3, false),
        ("", 4, false),
    ] {
        assert_eq!(
            claim_custody_admitted("member-a", member, 3, epoch),
            admitted,
            "{member} {epoch}"
        );
    }
}

#[test]
fn only_an_expired_claim_waits() {
    assert_eq!(claim_cutoff(Expired, 40), Some(40));
    assert_eq!(claim_cutoff(TerminatedOwner, 40), None);
    assert_eq!(claim_cutoff(Unclaimed, 40), None);
}

#[test]
fn only_a_death_claim_reads_the_holder() {
    assert_eq!(
        claim_termination(TerminatedOwner, "member-a"),
        Some("member-a")
    );
    assert_eq!(claim_termination(Expired, "member-a"), None);
    assert_eq!(claim_termination(Unclaimed, "member-a"), None);
}

#[test]
fn only_a_read_death_lets_the_claim_go_on() {
    assert!(claim_death_witnessed(TerminatedOwner, Some(())));
    assert!(!claim_death_witnessed(TerminatedOwner, None::<()>));
    assert!(claim_death_witnessed(Expired, None::<()>));
    assert!(claim_death_witnessed(Unclaimed, None::<()>));
}

/// A phase write starts again after a transient start failure. A claim does not.
#[test]
fn a_claim_that_never_started_is_not_repeated() {
    use PhaseResult::*;
    for (result, next) in [
        (StartFailed { transient: true }, PhaseNext::Refuse),
        (StartFailed { transient: false }, PhaseNext::Refuse),
        (Applied, PhaseNext::Commit),
        (Replayed, PhaseNext::Answer),
        (Refused, PhaseNext::Answer),
        (WriteFailed { transient: true }, PhaseNext::Retry),
        (WriteFailed { transient: false }, PhaseNext::Refuse),
        (Committed, PhaseNext::Publish),
        (CommitAborted, PhaseNext::Retry),
        (CommitUnknown, PhaseNext::ReadBack),
        (CommitFailed, PhaseNext::Refuse),
    ] {
        assert_eq!(claim_next(result), next, "{result:?}");
    }
}

#[test]
fn an_unnamed_member_has_no_row() {
    assert_eq!(named_member(""), None);
    assert_eq!(named_member("member-a"), Some("member-a"));
}

#[test]
fn the_holder_reacquires() {
    assert_eq!(lease_claim("member-a", "member-a"), LeaseClaim::Reacquire);
    assert_eq!(lease_claim("member-a", "member-b"), LeaseClaim::TakeOver);
}

#[test]
fn a_new_member_passes_the_reservations() {
    let unread = |_| -> Result<u64, ()> { panic!("no reservation is read") };
    assert_eq!(
        claimed_epoch(0, "member-a", "member-b", 4, unread),
        Ok(0),
        "no owner stays no owner"
    );
    assert_eq!(claimed_epoch(3, "member-a", "member-a", 3, unread), Ok(3));
    assert_eq!(
        claimed_epoch(3, "member-a", "member-b", 4, |epoch| Ok::<_, ()>(epoch + 5)),
        Ok(9)
    );
    assert_eq!(
        claimed_epoch(3, "member-a", "member-b", 4, |_| Err("corrupt")),
        Err("corrupt")
    );
}

#[test]
fn a_claim_writes_exactly_its_fence() {
    let written = |fence| PreemptionOutcome::Applied { fence };
    assert_eq!(
        claimed_fence(written(2), 2, "next"),
        Ok(Confirmed::Applied("next"))
    );
    assert_eq!(claimed_fence(written(3), 2, "next"), Err(OtherFence));
    assert_eq!(
        claimed_fence(PreemptionOutcome::StaleFence, 2, "next"),
        Ok(Confirmed::StaleFence)
    );
    assert_eq!(
        claimed_fence(PreemptionOutcome::Superseded, 2, "next"),
        Ok(Confirmed::Superseded)
    );
}

#[test]
fn an_executing_lease_ends_at_its_deadline() {
    assert_eq!(renewed_until(Executing, 90, 40, 60), Some(60));
    assert_eq!(renewed_until(Executing, 50, 40, 60), Some(50));
    assert_eq!(renewed_until(Executing, 90, 60, 60), None);
    assert_eq!(renewed_until(FencingRollback, 90, 60, 60), Some(90));
    assert_eq!(renewed_until(FencingRollback, 60, 60, 10), None);
}

fn held() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sbx_claim_rules".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "revive-a".into(),
            MajorOpKind::ReviveSandbox,
            "member-a".into(),
            1_000,
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 2,
        attempt: 1,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-a".into(),
            boot_id: "boot-a".into(),
            home_identity: "home-a".into(),
        },
    }
}

#[test]
fn a_renewal_is_the_same_longer_lease() {
    let expected = held();
    let longer = |by: i64| {
        let mut stored = held();
        stored.lease.lease_until_ms += by;
        stored
    };
    assert_eq!(confirmed_renewal(None, &expected), None);
    for by in [0, 1] {
        assert_eq!(
            confirmed_renewal(Some(longer(by)), &expected),
            Some(longer(by))
        );
    }
    assert_eq!(confirmed_renewal(Some(longer(-1)), &expected), None);
    let changes: [fn(&mut OperationContext); 12] = [
        |ctx| ctx.sandbox_id = SandboxId("sbx_other".into()),
        |ctx| ctx.resource = OperationResource::Agent("agent-a".into()),
        |ctx| ctx.owner_epoch += 1,
        |ctx| ctx.runtime_generation += 1,
        |ctx| ctx.attempt += 1,
        |ctx| ctx.lease.op_id = "revive-b".into(),
        |ctx| ctx.lease.op_kind = MajorOpKind::PauseSandbox,
        |ctx| ctx.lease.op_fence += 1,
        |ctx| ctx.lease.owner_member = "member-b".into(),
        |ctx| ctx.lease.deadline_at_ms += 1,
        |ctx| ctx.lease.phase = FencingRollback,
        |ctx| {
            ctx.quiescence_target = QuiescenceTarget::RetainedRuntime {
                runtime_id: "runtime-a".into(),
                boot_id: "boot-b".into(),
                home_identity: "home-a".into(),
            }
        },
    ];
    for (change, altered) in changes.iter().enumerate() {
        let mut other = longer(1);
        altered(&mut other);
        assert_eq!(
            confirmed_renewal(Some(other), &expected),
            None,
            "change {change}"
        );
    }
}

#[test]
fn a_refused_renewal_tries_the_rollback() {
    assert_eq!(
        renewal_retry_phase(&Confirmed::Superseded, Executing),
        Some(FencingRollback)
    );
    assert_eq!(
        renewal_retry_phase(&Confirmed::Superseded, FencingRollback),
        None
    );
    for outcome in [
        Confirmed::Applied(()),
        Confirmed::Replayed(()),
        Confirmed::StaleFence,
    ] {
        assert_eq!(renewal_retry_phase(&outcome, Executing), None);
    }
}

#[test]
fn only_a_held_sandbox_lease_is_released() {
    use OperationResource::{Agent, Sandbox, Workspace};
    assert!(lease_release_admitted(&Sandbox, "member-a"));
    assert!(!lease_release_admitted(&Sandbox, ""));
    assert!(!lease_release_admitted(
        &Workspace("ws-a".into()),
        "member-a"
    ));
    assert!(!lease_release_admitted(
        &Agent("agent-a".into()),
        "member-a"
    ));
}

#[test]
fn a_lost_dispatch_ends_only_a_create() {
    use LostIssuance::{Predecessor, Settled};
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox, ReviveSandbox};
    for (lost, kind, phase, fence, admitted) in [
        (Predecessor, ClaimPreparedSandbox, Executing, 4, true),
        (Predecessor, ClaimPreparedSandbox, Executing, 3, false),
        (Predecessor, ClaimPreparedSandbox, FencingRollback, 4, false),
        (Predecessor, ProvisionSandbox, Executing, 4, false),
        (Settled, ProvisionSandbox, Executing, 3, true),
        (Settled, ClaimPreparedSandbox, Executing, 3, true),
        (Settled, ReviveSandbox, Executing, 4, false),
        (Settled, ProvisionSandbox, FencingRollback, 4, false),
    ] {
        assert_eq!(
            lost_issuance_admitted(lost, kind, phase, fence, 3),
            admitted,
            "{lost:?} {kind:?} {phase:?} {fence}"
        );
    }
}

#[test]
fn an_unknown_commit_is_never_repeated() {
    use PhaseResult::*;
    for (result, next) in [
        (StartFailed { transient: true }, PhaseNext::Retry),
        (StartFailed { transient: false }, PhaseNext::Refuse),
        (Applied, PhaseNext::Commit),
        (Replayed, PhaseNext::Answer),
        (Refused, PhaseNext::Answer),
        (WriteFailed { transient: true }, PhaseNext::Retry),
        (WriteFailed { transient: false }, PhaseNext::Refuse),
        (Committed, PhaseNext::Publish),
        (CommitAborted, PhaseNext::Retry),
        (CommitUnknown, PhaseNext::ReadBack),
        (CommitFailed, PhaseNext::Refuse),
    ] {
        assert_eq!(phase_next(result), next, "{result:?}");
    }
}

#[test]
fn an_end_without_an_answer_is_unconfirmed() {
    use PhaseResult::*;
    for (result, outcome) in [
        (Committed, MeasuredOutcome::Committed),
        (Replayed, MeasuredOutcome::ConfirmedByReadback),
        (Refused, MeasuredOutcome::Refused),
        (StartFailed { transient: true }, MeasuredOutcome::Aborted),
        (WriteFailed { transient: true }, MeasuredOutcome::Aborted),
        (CommitAborted, MeasuredOutcome::Aborted),
        (
            WriteFailed { transient: false },
            MeasuredOutcome::Unconfirmed,
        ),
        (CommitFailed, MeasuredOutcome::Unconfirmed),
    ] {
        assert_eq!(phase_outcome(result), outcome, "{result:?}");
    }
}

#[test]
fn only_a_known_answer_waits_for_its_abort() {
    assert!(abort_awaits_reply(MeasuredOutcome::Refused));
    assert!(abort_awaits_reply(MeasuredOutcome::ConfirmedByReadback));
    assert!(!abort_awaits_reply(MeasuredOutcome::Aborted));
    assert!(!abort_awaits_reply(MeasuredOutcome::Unconfirmed));
}

#[test]
fn an_unanswered_abort_is_unconfirmed() {
    for outcome in [MeasuredOutcome::Refused, MeasuredOutcome::Aborted] {
        assert_eq!(acknowledged_outcome(outcome, true), outcome);
        assert_eq!(
            acknowledged_outcome(outcome, false),
            MeasuredOutcome::Unconfirmed
        );
    }
}

#[test]
fn a_missing_write_is_not_confirmed() {
    assert_eq!(readback_outcome(true), MeasuredOutcome::ConfirmedByReadback);
    assert_eq!(readback_outcome(false), MeasuredOutcome::Unconfirmed);
}

#[test]
fn only_the_driver_can_be_transient() {
    let never = |_: u8| -> bool { panic!("no driver error is judged") };
    for (written, result) in [
        (Confirmed::Applied(7), PhaseResult::Applied),
        (Confirmed::Replayed(7), PhaseResult::Replayed),
        (Confirmed::StaleFence, PhaseResult::Refused),
        (Confirmed::Superseded, PhaseResult::Refused),
    ] {
        assert_eq!(write_result(Ok(&written), never), result);
    }
    let failed = |transient| PhaseResult::WriteFailed { transient };
    assert_eq!(write_result::<u8, u8>(Err(None), never), failed(false));
    for transient in [true, false] {
        assert_eq!(
            write_result::<u8, u8>(Err(Some(1)), |_| transient),
            failed(transient)
        );
    }
}

#[test]
fn a_refused_write_keeps_its_reason() {
    for (outcome, confirmed) in [
        (TransitionOutcome::Applied, Confirmed::Applied(())),
        (TransitionOutcome::StaleFence, Confirmed::StaleFence),
        (TransitionOutcome::Superseded, Confirmed::Superseded),
    ] {
        assert_eq!(confirmed_transition(outcome), confirmed);
    }
}

#[test]
fn only_the_current_fence_writes() {
    assert_eq!(fence_refusal::<()>(FenceCheck::Current), None);
    assert_eq!(
        fence_refusal::<()>(FenceCheck::StaleFence),
        Some(Confirmed::StaleFence)
    );
    assert_eq!(
        fence_refusal::<()>(FenceCheck::Superseded),
        Some(Confirmed::Superseded)
    );
}

#[test]
fn a_missing_row_confirms_no_claim() {
    for (fence, claim) in [
        (FenceCheck::Current, Confirmed::<()>::Superseded),
        (FenceCheck::Superseded, Confirmed::Superseded),
        (FenceCheck::StaleFence, Confirmed::StaleFence),
    ] {
        assert_eq!(missing_claim(fence), claim);
    }
}

#[test]
fn an_unowned_context_expects_no_epoch() {
    assert_eq!(expected_receiver_epoch(0), Ok(None));
    assert_eq!(expected_receiver_epoch(3), Ok(Some(3)));
    assert_eq!(expected_receiver_epoch(1 << 63), Err(EpochOutOfRange));
}
