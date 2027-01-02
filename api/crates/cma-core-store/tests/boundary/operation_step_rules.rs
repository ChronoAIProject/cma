use cma_core_store::{
    operation_rules::displaced_lease_rules::held_lease,
    sandbox_transactions::{operation_claim_rules::ClaimPolicy, operation_step_rules::*},
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    OpExecPhase,
};

#[test]
fn only_a_named_member_ends() {
    assert_eq!(member_end(""), None);
    let end = MemberEnd {
        member: "member",
        ended_by: "terminated_by_incarnation",
        text_type: "string",
        expired: "expires_at",
    };
    assert_eq!(member_end("member"), Some(end));
}

#[test]
fn a_renewal_is_read_back_after_one_write() {
    use OpExecPhase::{Executing, FencingRollback};
    let live = RenewalFacts {
        phase: Executing,
        held_ms: 50,
        deadline_ms: 90,
        renewed_ms: Some(Some(70)),
        written: None,
    };
    let renewed = |phase, held_ms, renewed_ms| {
        renewal_step(&RenewalFacts {
            phase,
            held_ms,
            renewed_ms: Some(Some(renewed_ms)),
            ..live
        })
    };
    assert_eq!(
        renewal_step(&RenewalFacts {
            renewed_ms: None,
            ..live
        }),
        RenewalStep::ReadTime
    );
    for written in [None, Some(false), Some(true)] {
        let ended = RenewalFacts {
            renewed_ms: Some(None),
            written,
            ..live
        };
        assert_eq!(renewal_step(&ended), RenewalStep::Mismatch);
        let last = RenewalFacts {
            held_ms: 90,
            renewed_ms: Some(Some(110)),
            written,
            ..live
        };
        assert_eq!(renewal_step(&last), RenewalStep::AtDeadline);
    }
    assert_eq!(renewal_step(&live), RenewalStep::Write(70));
    assert_eq!(renewed(Executing, 50, 110), RenewalStep::Write(90));
    assert_eq!(renewed(FencingRollback, 90, 110), RenewalStep::Write(110));
    assert_eq!(renewed(Executing, 70, 70), RenewalStep::AtDeadline);
    let step = |written| {
        renewal_step(&RenewalFacts {
            written: Some(written),
            ..live
        })
    };
    assert_eq!(
        (step(false), step(true)),
        (RenewalStep::Mismatch, RenewalStep::ReadBack(70))
    );
}

#[test]
fn an_unanswered_marker_is_read_back() {
    for written in [None, Some(Ok("marker")), Some(Err("session"))] {
        assert_eq!(
            lost_dispatch_step(false, written),
            LostDispatchStep::Superseded
        );
    }
    let step =
        |written: Option<Result<&'static str, &'static str>>| lost_dispatch_step(true, written);
    assert_eq!(step(None), LostDispatchStep::Write);
    assert_eq!(step(Some(Ok("marker"))), LostDispatchStep::Answer("marker"));
    assert_eq!(
        step(Some(Err("session"))),
        LostDispatchStep::ReadBack("session")
    );
}

#[test]
fn a_claim_stops_after_five_aborts() {
    for custody in [false, true] {
        assert_eq!(
            claim_run(false, custody, 5, Some("aborted")),
            ClaimRun::Superseded
        );
    }
    assert_eq!(
        claim_run(true, false, 5, Some("aborted")),
        ClaimRun::InvalidCustody
    );
    assert_eq!(
        claim_run(true, true, 0, None::<&str>),
        ClaimRun::Attempt { repeated: false }
    );
    for attempts in 1..5 {
        let run = claim_run(true, true, attempts, Some("aborted"));
        assert_eq!(run, ClaimRun::Attempt { repeated: true }, "{attempts}");
    }
    assert_eq!(
        claim_run(true, true, 5, Some("aborted")),
        ClaimRun::GiveUp("aborted")
    );
}

#[test]
fn a_release_needs_the_same_sandbox_state() {
    let lease = LeaseObservation {
        kind: MajorOpKind::ReviveSandbox,
        id: "revive-1",
        phase: OpExecPhase::Executing,
        fence: 3,
        owner: "member",
        until_ms: 50,
        deadline_ms: 90,
        origin: 3,
    };
    let held = held_sandbox_lease("sandbox", 7, "reviving", &lease, 3);
    assert_eq!((held.shard, held.status), (7, "reviving"));
    assert_eq!(held.lease, held_lease("sandbox", &lease, 3));
}

#[test]
fn a_claim_waits_for_the_next_retry() {
    for (policy, ended_by_ms) in [
        (ClaimPolicy::Expired, Some(90)),
        (ClaimPolicy::TerminatedOwner, None),
        (ClaimPolicy::Unclaimed, None),
    ] {
        let expected = ClaimableLease {
            until_ms: 60,
            ended_by_ms,
            retry_at: "op_retry_at_ms",
            retry_by_ms: 90,
        };
        assert_eq!(claimable_lease(policy, 60, 90), expected);
    }
}

#[test]
fn a_stuck_lease_is_refused_before_its_epoch() {
    assert_eq!(
        claim_successor(None::<&str>, Err("epoch")),
        Err(NoSuccessor::Lease)
    );
    assert_eq!(
        claim_successor(None::<&str>, Ok::<_, &str>(4)),
        Err(NoSuccessor::Lease)
    );
    assert_eq!(
        claim_successor(Some("lease"), Err("epoch")),
        Err(NoSuccessor::Epoch("epoch"))
    );
    assert_eq!(
        claim_successor(Some("lease"), Ok::<_, &str>(4)),
        Ok(("lease", 4))
    );
}

#[test]
fn a_missing_result_is_not_handed_over() {
    assert!(handed_result(true, true));
    assert!(
        !handed_result(false, true) && !handed_result(true, false) && !handed_result(false, false)
    );
}
