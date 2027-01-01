//! The steps of the command worker at the edges of their times, states and identities.
use cma_conversation_service::agent_command_worker::{
    claim_rules::*, discovery_rules::*, pacing_rules::*, run_rules::*, settle_rules::*,
    waiting_rules::*,
};

const KINDS: [WorkKind; 3] = [WorkKind::Interrupt, WorkKind::Followup, WorkKind::Other];
const YES_NO: [bool; 2] = [false, true];

fn waiting(kind: WorkKind) -> Waiting {
    Waiting {
        kind,
        state: WorkState::Queued,
        dispatched: false,
        lease: WorkLease::Free,
        deadline: Some(100),
    }
}

#[test]
fn a_queue_ends_at_its_deadline() {
    assert!(!queue_ended(Some(100), Some(99)));
    assert!(queue_ended(Some(100), Some(100)));
    assert!(queue_ended(Some(100), Some(u64::MAX)));
    assert!(!queue_ended(None, Some(100)));
    assert!(!queue_ended(Some(100), None));
}

#[test]
fn only_free_queued_work_is_claimed() {
    for kind in KINDS {
        let free = waiting(kind);
        assert!(claimable(free, Some(50)) && claimable(free, None));
        for (until, open) in [
            (Some(51), false),
            (Some(50), true),
            (Some(49), true),
            (None, true),
        ] {
            let lease = WorkLease::Until(until);
            assert_eq!(claimable(Waiting { lease, ..free }, Some(50)), open);
        }
        let dispatched = true;
        assert!(!claimable(Waiting { dispatched, ..free }, Some(50)));
        for state in [WorkState::Running, WorkState::Ended] {
            assert!(!claimable(Waiting { state, ..free }, Some(50)));
        }
    }
}

#[test]
fn only_the_asked_command_is_driven() {
    assert!(found_command("acmd_1", "acmd_1"));
    assert!(!found_command("acmd_1", "acmd_2"));
    assert!(!found_command("acmd_1", "acmd_1 "));
}

#[test]
fn a_scanned_row_serves_one_open_stop() {
    for kind in KINDS {
        let stop = kind == WorkKind::Interrupt;
        assert_eq!(scanned_stop(waiting(kind), Some(99)), stop);
        assert!(!scanned_stop(waiting(kind), Some(100)));
    }
    let leased = Waiting {
        lease: WorkLease::Until(Some(99)),
        ..waiting(WorkKind::Interrupt)
    };
    assert!(!scanned_stop(leased, Some(98)));
    assert!(scanned_stop(leased, Some(99)));
}

#[test]
fn each_run_takes_one_step() {
    for kind in KINDS {
        let open = waiting(kind);
        let bound = Waiting {
            dispatched: true,
            ..open
        };
        let ended = Waiting {
            state: WorkState::Ended,
            ..bound
        };
        let leased = Waiting {
            lease: WorkLease::Until(Some(51)),
            ..open
        };
        for (work, retry_after, now, step) in [
            (ended, Some(60), Some(50), RunStep::Ended),
            (bound, Some(60), Some(50), RunStep::Reconcile),
            (open, Some(60), Some(50), RunStep::Pause(10)),
            (open, Some(50), Some(50), RunStep::Open),
            (open, Some(200), Some(100), RunStep::Open),
            (open, None, Some(50), RunStep::Open),
            (open, Some(60), None, RunStep::Open),
            (leased, None, Some(50), RunStep::Idle),
            (leased, Some(60), Some(50), RunStep::Pause(10)),
        ] {
            assert_eq!(run_step(work, retry_after, now), step);
        }
    }
}

#[test]
fn only_a_waiting_person_asks_the_owner_first() {
    for kind in KINDS {
        for ready in YES_NO {
            for busy in YES_NO {
                let owner = Some(OwnerState { ready, busy });
                let step = match (kind, ready, busy) {
                    (WorkKind::Other, ..) => OwnerStep::Open,
                    (_, true, false) => OwnerStep::AskLocal,
                    _ => OwnerStep::Defer,
                };
                assert_eq!(owner_step(waiting(kind), Some(99), owner), step);
                assert_eq!(owner_step(waiting(kind), Some(100), owner), OwnerStep::Open);
            }
        }
        assert_eq!(owner_step(waiting(kind), Some(99), None), OwnerStep::Open);
    }
}

#[test]
fn a_prompt_needs_time_of_its_owner() {
    for message in YES_NO {
        let sender = Sender {
            actor: Actor::Human,
            source: Source::Api,
            message,
        };
        assert_eq!(prompt_waits(sender, Some(false)), message);
        assert!(!prompt_waits(sender, Some(true)));
        assert!(!prompt_waits(sender, None));
    }
}

#[test]
fn a_revival_proof_runs_nothing() {
    assert_eq!(claim_proof(Proof::Absent), ProofUse::Without);
    assert_eq!(claim_proof(Proof::Execute), ProofUse::Use);
    for same_command in YES_NO {
        assert_eq!(
            claim_proof(Proof::Revive { same_command }),
            ProofUse::Refuse
        );
    }
}

#[test]
fn a_revival_needs_the_proof_of_its_command() {
    assert_eq!(revival_proof(Proof::Absent), ProofUse::Without);
    assert_eq!(revival_proof(Proof::Execute), ProofUse::Refuse);
    for (same_command, proof) in [(true, ProofUse::Use), (false, ProofUse::Refuse)] {
        assert_eq!(revival_proof(Proof::Revive { same_command }), proof);
    }
}

#[test]
fn only_open_work_is_prepared() {
    for kind in KINDS {
        assert!(preparable(waiting(kind), Some(99)));
        assert!(!preparable(waiting(kind), Some(100)));
        let leased = Waiting {
            lease: WorkLease::Until(Some(50)),
            ..waiting(kind)
        };
        assert!(!preparable(leased, Some(49)) && preparable(leased, Some(50)));
    }
}

#[test]
fn a_slow_or_refused_check_is_reported() {
    use ReadinessReport::{NotReady, Nothing, Stop};
    for (kind, elapsed, readiness, report) in [
        (WorkKind::Interrupt, 99, Readiness::Ready, Nothing),
        (WorkKind::Interrupt, 100, Readiness::Ready, Stop),
        (WorkKind::Interrupt, 0, Readiness::ActiveTurn, Stop),
        (WorkKind::Interrupt, 0, Readiness::Other, Stop),
        (WorkKind::Followup, 5_000, Readiness::Ready, Nothing),
        (WorkKind::Followup, 5_000, Readiness::Preparation, Nothing),
        (WorkKind::Other, 5_000, Readiness::ActiveTurn, Nothing),
        (WorkKind::Other, 0, Readiness::Other, NotReady),
    ] {
        assert_eq!(readiness_report(kind, elapsed, readiness), report);
    }
}

#[test]
fn open_money_is_looked_at_again() {
    assert_eq!(funding_pause(FundingAnswer::Refused, 15), 15);
    assert_eq!(funding_pause(FundingAnswer::Late, 15), 15);
    assert_eq!(funding_pause(FundingAnswer::Settled, 15), 0);
}

#[test]
fn an_unseen_command_may_still_hold_money() {
    assert_eq!(unseen_pause(true, 15), 15);
    assert_eq!(unseen_pause(false, 15), 0);
}

#[test]
fn money_is_settled_after_a_dispatch_or_an_end() {
    for state in [WorkState::Queued, WorkState::Running, WorkState::Ended] {
        for dispatched in YES_NO {
            let work = Waiting {
                state,
                dispatched,
                ..waiting(WorkKind::Other)
            };
            assert_eq!(funding_due(work), dispatched || state == WorkState::Ended);
        }
    }
}

#[test]
fn only_agent_writes_need_the_owner() {
    assert!(owner_needed(true, true));
    assert!(!owner_needed(true, false) && !owner_needed(false, true));
}

#[test]
fn only_a_stale_continuation_is_repeated() {
    let stale = ReconcileEnd::StaleClaim;
    assert!(reconcile_again(stale, true, true));
    for (end, owned, continued) in [
        (ReconcileEnd::Done, true, true),
        (ReconcileEnd::Refused, true, true),
        (stale, false, true),
        (stale, true, false),
    ] {
        assert!(!reconcile_again(end, owned, continued));
    }
}

#[test]
fn ended_work_is_not_checked_again() {
    assert_eq!(dispatched_pause(WorkState::Queued, 7), 7);
    assert_eq!(dispatched_pause(WorkState::Running, 7), 7);
    assert_eq!(dispatched_pause(WorkState::Ended, 7), 0);
}

#[test]
fn a_stop_lease_ends_with_its_queue() {
    let stop = waiting(WorkKind::Interrupt);
    assert_eq!(lease_end(stop, Some(69), Some(99)), LeaseEnd::Full);
    assert_eq!(lease_end(stop, Some(70), Some(100)), LeaseEnd::AtDeadline);
    assert_eq!(lease_end(stop, Some(99), Some(129)), LeaseEnd::AtDeadline);
    assert_eq!(lease_end(stop, Some(100), Some(130)), LeaseEnd::QueueEnded);
    for kind in [WorkKind::Followup, WorkKind::Other] {
        let end = lease_end(waiting(kind), Some(100), Some(130));
        assert_eq!(end, LeaseEnd::Full);
    }
}

#[test]
fn only_a_capped_stop_is_planned() {
    let (end, later) = ("2027-01-01T00:00:30Z", "2027-01-01T00:00:31Z");
    assert!(planned_stop(WorkKind::Interrupt, end, end, true));
    assert!(!planned_stop(WorkKind::Interrupt, end, later, true));
    assert!(!planned_stop(WorkKind::Interrupt, end, end, false));
    assert!(!planned_stop(WorkKind::Followup, end, end, true));
}

#[test]
fn a_claim_follows_the_observed_command() {
    let seen = ClaimView {
        holder: "worker",
        agent: "agt_1",
        key: "digest",
        target_turn: Some(4),
        revision: 7,
    };
    let next = ClaimView {
        revision: 8,
        ..seen
    };
    assert!(claim_matches(seen, next, true, false));
    assert!(!claim_matches(seen, next, false, false));
    assert!(!claim_matches(seen, next, true, true));
    for claimed in [
        seen,
        ClaimView {
            revision: 9,
            ..seen
        },
        ClaimView {
            holder: "other",
            ..next
        },
        ClaimView {
            agent: "agt_2",
            ..next
        },
        ClaimView {
            key: "other digest",
            ..next
        },
        ClaimView {
            target_turn: Some(5),
            ..next
        },
        ClaimView {
            target_turn: None,
            ..next
        },
    ] {
        assert!(!claim_matches(seen, claimed, true, false), "{claimed:?}");
    }
    let last = ClaimView {
        revision: u64::MAX,
        ..seen
    };
    assert!(!claim_matches(
        last,
        ClaimView {
            revision: 0,
            ..seen
        },
        true,
        false
    ));
}

#[test]
fn only_a_blocking_stop_is_retired() {
    let stop = LastOperation::Stop { blocks: true };
    let asks = |kind, sandbox, agent, last| ended_stop_recovery(kind, sandbox, agent, last);
    assert!(asks(WorkKind::Followup, "active", "ready", stop));
    assert!(!asks(WorkKind::Interrupt, "active", "ready", stop));
    assert!(!asks(WorkKind::Other, "active", "ready", stop));
    for other in ["", "paused", "Active", "ready"] {
        assert!(!asks(WorkKind::Followup, other, "ready", stop));
    }
    for other in ["", "working", "Ready", "active"] {
        assert!(!asks(WorkKind::Followup, "active", other, stop));
    }
    for last in [
        LastOperation::Absent,
        LastOperation::Stop { blocks: false },
        LastOperation::Other { blocks: true },
    ] {
        assert!(!asks(WorkKind::Followup, "active", "ready", last));
    }
}

#[test]
fn a_wait_names_its_first_reason() {
    for last in [
        LastOperation::Stop { blocks: true },
        LastOperation::Other { blocks: true },
    ] {
        assert_eq!(lane_wait(last, true, true), LaneWait::Operation);
    }
    for last in [
        LastOperation::Absent,
        LastOperation::Stop { blocks: false },
        LastOperation::Other { blocks: false },
    ] {
        assert_eq!(lane_wait(last, true, true), LaneWait::Timeout);
        assert_eq!(lane_wait(last, false, true), LaneWait::Message);
        assert_eq!(lane_wait(last, false, false), LaneWait::Lane);
    }
}

#[test]
fn a_late_stop_looks_again_soon() {
    assert!(late_stop(waiting(WorkKind::Interrupt), Some(100)));
    assert!(!late_stop(waiting(WorkKind::Interrupt), Some(99)));
    assert!(!late_stop(waiting(WorkKind::Followup), Some(100)));
}

#[test]
fn an_attempt_without_a_claim_settles_what_it_saw() {
    let work = waiting(WorkKind::Interrupt);
    let answers = [
        (Attempt::Finished, Settlement::Corrupt),
        (Attempt::Retry, Settlement::Retry),
        (Attempt::RetryAttachment, Settlement::Retry),
        (Attempt::Reject("code"), Settlement::Reject("code")),
    ];
    for (attempt, settled) in answers {
        assert_eq!(unclaimed_settlement(true, work, Some(99), attempt), settled);
        assert_eq!(
            unclaimed_settlement(true, work, Some(100), attempt),
            Settlement::TimedOut
        );
        assert_eq!(
            unclaimed_settlement(false, work, Some(100), attempt),
            Settlement::Leave
        );
    }
}

#[test]
fn only_its_holder_ends_an_expired_stop() {
    let stop = Waiting {
        lease: WorkLease::Until(Some(100)),
        ..waiting(WorkKind::Interrupt)
    };
    let own = HeldClaim {
        agent: "agt_1",
        command: "acmd_1",
        holder: "worker",
        fence: 7,
    };
    assert!(expired_stop(stop, Some(100), Some(own), own));
    assert!(!expired_stop(stop, Some(99), Some(own), own));
    assert!(!expired_stop(stop, Some(100), None, own));
    for other in [
        HeldClaim {
            agent: "agt_2",
            ..own
        },
        HeldClaim {
            command: "acmd_2",
            ..own
        },
        HeldClaim {
            holder: "other",
            ..own
        },
        HeldClaim { fence: 8, ..own },
    ] {
        assert!(!expired_stop(stop, Some(100), Some(other), own));
    }
    for work in [
        Waiting {
            kind: WorkKind::Followup,
            ..stop
        },
        Waiting {
            dispatched: true,
            ..stop
        },
        Waiting {
            lease: WorkLease::Until(Some(101)),
            ..stop
        },
    ] {
        assert!(!expired_stop(work, Some(100), Some(own), own));
    }
}

#[test]
fn a_holder_keeps_the_code_of_a_refusal() {
    let work = waiting(WorkKind::Followup);
    for (now, retry) in [(99, Settlement::Retry), (100, Settlement::TimedOut)] {
        for (attempt, settled) in [
            (Attempt::Finished, Settlement::Corrupt),
            (Attempt::Retry, retry),
            (Attempt::RetryAttachment, retry),
            (Attempt::Reject("code"), Settlement::Reject("code")),
        ] {
            assert_eq!(claimed_settlement(work, Some(now), attempt), settled);
        }
    }
}

#[test]
fn an_attachment_wait_keeps_its_least_pause() {
    for (message, pause) in [(1, 5), (5, 5), (15, 15)] {
        let paces = ReleasePaces {
            control: 2,
            message,
            least: 5,
        };
        let waits = Attempt::<u8>::RetryAttachment;
        assert_eq!(release_pause(waits, true, paces), pause);
        assert_eq!(release_pause(waits, false, paces), 2);
        for append in YES_NO {
            for free in [Attempt::Retry, Attempt::Finished, Attempt::Reject(1)] {
                assert_eq!(release_pause(free, append, paces), 0);
            }
        }
    }
}

#[test]
fn a_page_fits_one_read_of_heads() {
    assert!(discovery_limit(0, 50) && discovery_limit(50, 50));
    assert!(!discovery_limit(51, 50) && !discovery_limit(u16::MAX, 50));
}

#[test]
fn a_stop_is_open_until_its_dispatch() {
    for kind in KINDS {
        let work = waiting(kind);
        assert_eq!(open_stop(work), kind == WorkKind::Interrupt);
        let dispatched = true;
        assert!(!open_stop(Waiting { dispatched, ..work }));
    }
}

#[test]
fn a_followup_is_open_while_it_can_be_claimed() {
    for kind in KINDS {
        let followup = kind == WorkKind::Followup;
        assert_eq!(open_followup(waiting(kind), Some(99)), followup);
        assert!(!open_followup(waiting(kind), Some(100)));
        let leased = Waiting {
            lease: WorkLease::Until(Some(60)),
            ..waiting(kind)
        };
        assert!(!open_followup(leased, Some(59)));
        assert_eq!(open_followup(leased, Some(60)), followup);
    }
}

#[test]
fn another_owner_keeps_its_work() {
    for (kind, turn, now, leaves) in [
        (WorkKind::Interrupt, Some(3), 100, true),
        (WorkKind::Interrupt, None, 50, false),
        (WorkKind::Followup, None, 99, true),
        (WorkKind::Followup, Some(3), 100, false),
        (WorkKind::Other, Some(3), 50, false),
    ] {
        assert_eq!(deferable(waiting(kind), turn, Some(now)), leaves);
        let bound = Waiting {
            dispatched: true,
            ..waiting(kind)
        };
        assert!(deferable(bound, turn, Some(now)));
    }
}

#[test]
fn a_person_waits_for_a_turn() {
    for kind in KINDS {
        for first in YES_NO {
            let waits = first || kind != WorkKind::Other;
            assert_eq!(waits_for_turn(waiting(kind), first), waits);
            let bound = Waiting {
                dispatched: true,
                ..waiting(kind)
            };
            assert!(!waits_for_turn(bound, first));
        }
    }
}

#[test]
fn a_head_serves_followups_and_spaced_rechecks() {
    let bound = Waiting {
        dispatched: true,
        ..waiting(WorkKind::Followup)
    };
    assert!(needs_head(bound, 1, Some(50)));
    assert!(!needs_head(bound, 0, Some(50)));
    assert!(needs_head(waiting(WorkKind::Followup), 0, Some(99)));
    assert!(!needs_head(waiting(WorkKind::Followup), 1, Some(100)));
    assert!(!needs_head(waiting(WorkKind::Interrupt), 1, Some(50)));
}

#[test]
fn heads_are_read_for_a_use() {
    for owned in YES_NO {
        assert!(!reads_heads(0, 1, owned));
        assert!(reads_heads(1, 1, owned));
        assert_eq!(reads_heads(1, 0, owned), owned);
    }
}

#[test]
fn a_covered_running_turn_holds_followups() {
    let head = TurnHead {
        agent: "agt_1",
        state: HeadState::Working,
        generation: Some(1),
        last_sequence: 9,
        active_turn: Some(9),
    };
    assert!(running_turn_holds(head, "agt_1", 9));
    assert!(!running_turn_holds(head, "agt_1", 10));
    assert!(!running_turn_holds(head, "agt_2", 9));
    for other in [
        TurnHead {
            active_turn: Some(10),
            ..head
        },
        TurnHead {
            active_turn: Some(0),
            ..head
        },
        TurnHead {
            active_turn: None,
            ..head
        },
        TurnHead {
            generation: Some(0),
            ..head
        },
        TurnHead {
            generation: None,
            ..head
        },
        TurnHead {
            state: HeadState::Live,
            ..head
        },
        TurnHead {
            state: HeadState::Ended,
            ..head
        },
    ] {
        assert!(!running_turn_holds(other, "agt_1", 9), "{other:?}");
    }
}

#[test]
fn an_idle_agent_goes_to_its_preferred_member() {
    for state in [HeadState::Live, HeadState::Working, HeadState::Ended] {
        let head = TurnHead {
            agent: "agt_1",
            state,
            generation: None,
            last_sequence: 9,
            active_turn: None,
        };
        let live = state != HeadState::Ended;
        assert_eq!(idle_head_holds(head, true, Some(true)), live);
        assert!(!idle_head_holds(head, false, Some(true)));
        assert!(!idle_head_holds(head, true, Some(false)));
        assert!(!idle_head_holds(head, true, None));
        let active_turn = Some(3);
        assert!(!idle_head_holds(
            TurnHead {
                active_turn,
                ..head
            },
            true,
            Some(true)
        ));
    }
}

#[test]
fn the_sender_sets_the_pace() {
    let actors = [Actor::Human, Actor::Api, Actor::Channel, Actor::Other];
    let sources = [
        Source::UserInterface,
        Source::Api,
        Source::Channel,
        Source::Other,
    ];
    for actor in actors {
        for source in sources {
            for message in YES_NO {
                let sender = Sender {
                    actor,
                    source,
                    message,
                };
                let relayed = actor == Actor::Channel && source == Source::Channel;
                let person = matches!(actor, Actor::Human | Actor::Api)
                    && matches!(source, Source::UserInterface | Source::Api);
                assert_eq!(channel_message(sender), relayed && message);
                assert_eq!(early_recheck(sender, false), relayed && message);
                assert!(early_recheck(sender, true));
                assert_eq!(interactive_message(sender), person && message);
                assert_eq!(prompt_recheck(sender, 1), relayed);
                assert!(prompt_recheck(sender, 0));
            }
        }
    }
}
