use cma_operation_runner::fenced_timeout::turn_rules::*;

#[test]
fn claim_preserves_stored_deadlines_and_refuses_equality() {
    use ClaimWindow::*;
    // The memory path can retain a later supplied deadline.
    assert_eq!(
        turn_claim_window(Some(100), Some(110), Some(140)),
        LeaseDeadline
    );
    // The Mongo path can supply a deadline capped at five seconds.
    assert_eq!(
        turn_claim_window(Some(100), Some(110), Some(105)),
        QueueDeadline
    );
    assert_eq!(
        turn_claim_window(Some(100), Some(110), Some(103)),
        QueueDeadline
    );
    assert_eq!(
        turn_claim_window(Some(104), Some(105), Some(105)),
        QueueDeadline
    );
    assert_eq!(turn_claim_window(Some(105), Some(115), Some(105)), Expired);
    assert_eq!(turn_claim_window(Some(106), Some(116), Some(105)), Expired);
    assert_eq!(turn_claim_window(Some(100), Some(110), None), LeaseDeadline);
    assert_eq!(turn_claim_window(None, Some(110), Some(105)), QueueDeadline);
    assert_eq!(turn_claim_window(Some(105), None, Some(105)), Expired);
}

#[test]
fn retained_control_binds_one_message_and_turn() {
    let binding = ControlBinding {
        command: "interrupt",
        response_command: "prompt",
        response: "reply",
        turn: 5,
    };
    let control = ControlRecord {
        command: "interrupt",
        agent: "agent",
        owner: TurnOwner::Person("owner"),
        response: None,
        target: Some(5),
        dispatched_turn: None,
    };
    let source = SourceRecord {
        command: "prompt",
        agent: "agent",
        owner: TurnOwner::Person("owner"),
        response: Some("reply"),
        message: true,
        dispatched_turn: Some(5),
    };
    assert!(turn_binding_matches(binding, control, source));
    assert!(turn_binding_matches(
        binding,
        ControlRecord {
            dispatched_turn: Some(5),
            ..control
        },
        source,
    ));
    for other in [
        SourceRecord {
            owner: TurnOwner::Person("other"),
            ..source
        },
        SourceRecord {
            owner: TurnOwner::Organization("owner"),
            ..source
        },
        SourceRecord {
            command: "other",
            ..source
        },
        SourceRecord {
            agent: "other",
            ..source
        },
        SourceRecord {
            response: Some("other"),
            ..source
        },
        SourceRecord {
            dispatched_turn: Some(6),
            ..source
        },
        SourceRecord {
            dispatched_turn: None,
            ..source
        },
        SourceRecord {
            message: false,
            ..source
        },
    ] {
        assert!(!turn_binding_matches(binding, control, other));
    }
    for other in [
        ControlRecord {
            target: None,
            ..control
        },
        ControlRecord {
            dispatched_turn: Some(6),
            ..control
        },
        ControlRecord {
            response: Some("other"),
            ..control
        },
        ControlRecord {
            command: "other",
            ..control
        },
    ] {
        assert!(!turn_binding_matches(binding, other, source));
    }
}

#[test]
fn cancel_requires_the_exact_live_conversation() {
    let target = TurnDispatch {
        agent: "agent",
        conversation: "conversation",
        generation: 2,
        turn: 3,
        operation: 8,
    };
    let operation = ObservedOperation {
        sequence: 8,
        turn: 3,
        generation: 2,
        dispatch_fenced: true,
    };
    let current = TurnSnapshot {
        agent: "agent",
        conversation: Some("conversation"),
        generation: Some(2),
        turn: Some(3),
        stop_requested: false,
        agent_live: true,
        capturing: false,
        parent_active: true,
        operation: Some(operation),
    };
    assert!(turn_send_allowed(target, current));
    for snapshot in [
        TurnSnapshot {
            agent: "other",
            ..current
        },
        TurnSnapshot {
            conversation: Some("other"),
            ..current
        },
        TurnSnapshot {
            conversation: None,
            ..current
        },
        TurnSnapshot {
            generation: Some(3),
            ..current
        },
        TurnSnapshot {
            generation: None,
            ..current
        },
        TurnSnapshot {
            turn: Some(4),
            ..current
        },
        TurnSnapshot {
            turn: None,
            ..current
        },
        TurnSnapshot {
            stop_requested: true,
            ..current
        },
        TurnSnapshot {
            agent_live: false,
            ..current
        },
        TurnSnapshot {
            parent_active: false,
            ..current
        },
        TurnSnapshot {
            capturing: true,
            ..current
        },
        TurnSnapshot {
            operation: None,
            ..current
        },
    ] {
        assert!(!turn_send_allowed(target, snapshot));
    }
    for changed in [
        ObservedOperation {
            sequence: 9,
            ..operation
        },
        ObservedOperation {
            generation: 1,
            ..operation
        },
        ObservedOperation {
            turn: 4,
            ..operation
        },
        ObservedOperation {
            dispatch_fenced: false,
            ..operation
        },
    ] {
        assert!(!turn_send_allowed(
            target,
            TurnSnapshot {
                operation: Some(changed),
                ..current
            }
        ));
    }
}

#[test]
fn bind_checks_generation_before_the_turn_and_never_starts_one() {
    use BindDecision::*;
    let item = ProposedBind {
        last_sequence: 7,
        mutation_generation: 2,
        appended_at: "time",
        current_turn: Some(3),
        next_turn: Some(3),
        target: Some(3),
        operation: ObservedOperation {
            sequence: 8,
            turn: 3,
            generation: 2,
            dispatch_fenced: true,
        },
        fenced_at: "time",
        starts_turn: false,
    };
    assert_eq!(turn_bind(item), Bind);
    assert_eq!(
        turn_bind(ProposedBind {
            last_sequence: u64::MAX,
            ..item
        }),
        Corrupt
    );
    assert_eq!(
        turn_bind(ProposedBind {
            last_sequence: 5,
            mutation_generation: 1,
            ..item
        }),
        Conflict
    );
    assert_eq!(
        turn_bind(ProposedBind {
            current_turn: None,
            mutation_generation: 1,
            ..item
        }),
        WrongGeneration
    );
    assert_eq!(
        turn_bind(ProposedBind {
            current_turn: None,
            starts_turn: true,
            ..item
        }),
        WrongTurn
    );
    assert_eq!(
        turn_bind(ProposedBind {
            target: None,
            ..item
        }),
        WrongTurn
    );
    assert_eq!(
        turn_bind(ProposedBind {
            next_turn: None,
            ..item
        }),
        Conflict
    );
    assert_eq!(
        turn_bind(ProposedBind {
            appended_at: "later",
            ..item
        }),
        Conflict
    );
    assert_eq!(
        turn_bind(ProposedBind {
            starts_turn: true,
            ..item
        }),
        Conflict
    );
    let operation = ObservedOperation {
        dispatch_fenced: false,
        ..item.operation
    };
    assert_eq!(turn_bind(ProposedBind { operation, ..item }), Conflict);
}

#[test]
fn lost_reply_and_takeover_preserve_dispatch_and_custody() {
    use TurnSettlement::*;
    let claim = TurnClaim {
        agent: "a",
        command: "i",
        holder: "first",
        fence: 3,
    };
    let read = TurnReadback {
        same_receipt: true,
        expected_key: "key",
        key: "key",
        expected_turn: Some(2),
        turn: Some(2),
        terminal: false,
        dispatch: None,
        claim: Some(claim),
        lease: Some((claim, Some(105))),
        clock: Some(TurnClock {
            now: Some(105),
            deadline: Some(105),
        }),
        unchanged_record: true,
        queued: true,
        interrupt: true,
    };
    let retry = TurnAttempt::<u64>::Retry;
    assert_eq!(
        turn_settlement(
            TurnReadback {
                clock: None,
                ..read
            },
            retry
        ),
        ReadClock
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                clock: None,
                dispatch: Some(7),
                ..read
            },
            retry
        ),
        Reconcile
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                same_receipt: false,
                ..read
            },
            retry
        ),
        Corrupt
    );
    assert_eq!(turn_settlement(read, retry), TimeoutUnclaimed);
    assert_eq!(
        turn_settlement(TurnReadback { interrupt: false, ..read }, retry),
        StaleClaim
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                queued: false,
                ..read
            },
            retry
        ),
        StaleClaim
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                dispatch: Some(7),
                ..read
            },
            retry
        ),
        Reconcile
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                dispatch: Some(7),
                terminal: true,
                ..read
            },
            retry
        ),
        Terminal
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                dispatch: Some(7),
                turn: Some(3),
                ..read
            },
            retry
        ),
        Corrupt
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                key: "other",
                terminal: true,
                ..read
            },
            retry
        ),
        Corrupt
    );
    for changed in [
        TurnClaim {
            holder: "second",
            ..claim
        },
        TurnClaim { fence: 4, ..claim },
        TurnClaim {
            agent: "other",
            ..claim
        },
        TurnClaim {
            command: "other",
            ..claim
        },
    ] {
        let next = TurnReadback {
            lease: Some((changed, Some(110))),
            ..read
        };
        assert_eq!(turn_settlement(next, retry), StaleClaim);
        assert_eq!(
            turn_settlement(
                TurnReadback {
                    dispatch: Some(7),
                    ..next
                },
                retry
            ),
            Reconcile
        );
    }
    let held = TurnReadback {
        lease: Some((claim, Some(110))),
        ..read
    };
    assert_eq!(turn_settlement(held, retry), TimeoutClaimed);
    assert_eq!(
        turn_settlement(held, TurnAttempt::Reject(9)),
        RejectClaimed(9)
    );
    let live = TurnReadback {
        clock: Some(TurnClock {
            now: Some(104),
            deadline: Some(105),
        }),
        ..held
    };
    assert_eq!(turn_settlement(live, retry), Release);
    assert_eq!(
        turn_settlement(live, TurnAttempt::<u64>::RetryAttachment),
        ReleaseForAttachment
    );
    assert_eq!(turn_settlement(live, TurnAttempt::<u64>::Finished), Corrupt);
    let inline = TurnReadback {
        claim: None,
        ..live
    };
    assert_eq!(turn_settlement(inline, retry), Wait);
    assert_eq!(
        turn_settlement(inline, TurnAttempt::Reject(9)),
        RejectUnclaimed(9)
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                claim: None,
                ..read
            },
            retry
        ),
        TimeoutUnclaimed
    );
    assert_eq!(
        turn_settlement(
            TurnReadback {
                claim: None,
                unchanged_record: false,
                ..read
            },
            retry
        ),
        Superseded
    );
}

#[test]
fn renewal_never_shortens_a_claim() {
    use Renewal::*;
    assert_eq!(turn_renewal(Some(105), Some(105), 7), Extend(8));
    assert_eq!(turn_renewal(Some(105), Some(106), 7), Extend(8));
    assert_eq!(turn_renewal(Some(105), Some(104), u64::MAX), Invalid);
    assert_eq!(turn_renewal(Some(105), None, 7), Invalid);
    assert_eq!(turn_renewal(None, Some(105), 7), Extend(8));
    assert_eq!(turn_renewal(Some(105), Some(106), u64::MAX), Corrupt);
}

#[test]
fn observed_claim_cannot_take_a_successor() {
    let selected = SelectedCommand {
        id: "i",
        revision: 4,
    };
    assert!(turn_selection(None, selected));
    assert!(turn_selection(Some(selected), selected));
    assert!(!turn_selection(
        Some(SelectedCommand {
            revision: 3,
            ..selected
        }),
        selected
    ));
    assert!(!turn_selection(
        Some(SelectedCommand {
            id: "other",
            ..selected
        }),
        selected
    ));
}

#[test]
fn claim_receipt_refuses_wrong_identity_before_deadline_equality() {
    use ClaimReceipt::*;
    let expected = ExpectedClaim {
        agent: "agent",
        holder: "holder",
        key: "key",
        turn: Some(2),
        revision: 6,
    };
    let observed = ClaimedTurn {
        agent: "agent",
        holder: "holder",
        key: "key",
        turn: Some(2),
        revision: 7,
        dispatched: false,
        lease_until: Some(5),
    };
    assert_eq!(
        turn_claim_receipt(expected, observed, true, None),
        ReadClock
    );
    assert_eq!(
        turn_claim_receipt(
            expected,
            observed,
            true,
            Some(TurnClock {
                now: Some(4),
                deadline: Some(5)
            })
        ),
        Drive
    );
    assert_eq!(
        turn_claim_receipt(
            expected,
            observed,
            true,
            Some(TurnClock {
                now: Some(5),
                deadline: Some(5)
            })
        ),
        SettleTimeout
    );
    assert_eq!(
        turn_claim_receipt(
            expected,
            observed,
            true,
            Some(TurnClock {
                now: Some(5),
                deadline: Some(6)
            })
        ),
        Stale
    );
    assert_eq!(
        turn_claim_receipt(
            expected,
            observed,
            false,
            Some(TurnClock {
                now: Some(5),
                deadline: Some(5)
            })
        ),
        Corrupt
    );
    for changed in [
        ClaimedTurn {
            holder: "successor",
            ..observed
        },
        ClaimedTurn {
            agent: "other",
            ..observed
        },
        ClaimedTurn {
            key: "other",
            ..observed
        },
        ClaimedTurn {
            turn: Some(3),
            ..observed
        },
        ClaimedTurn {
            revision: 6,
            ..observed
        },
        ClaimedTurn {
            dispatched: true,
            ..observed
        },
    ] {
        assert_eq!(
            turn_claim_receipt(
                expected,
                changed,
                true,
                Some(TurnClock {
                    now: Some(5),
                    deadline: Some(5)
                })
            ),
            Corrupt
        );
    }
}

#[test]
fn inline_prediction_requires_authority_and_exact_deadline() {
    use InlineObservation::*;
    use InlineStep::*;
    let deadline = "2026-09-05T00:00:05Z";
    for (observation, expected) in [
        (NoLaneRead, ReadLane),
        (NoLane, ClaimStored),
        (Lane, Plan),
        (PlanRefused, ClaimStored),
        (Planned, Predict),
        (Busy, Wait),
        (Claimed, Execute),
    ] {
        assert_eq!(
            turn_inline(true, true, deadline, deadline, observation),
            expected
        );
        assert_eq!(
            turn_inline(false, true, deadline, deadline, observation),
            ClaimStored
        );
        assert_eq!(
            turn_inline(true, false, deadline, deadline, observation),
            ClaimStored
        );
        assert_eq!(
            turn_inline(
                true,
                true,
                "2026-09-05T00:00:05+00:00",
                deadline,
                observation
            ),
            ClaimStored
        );
    }
}

#[test]
fn a_missed_claim_recovers_before_sampling_the_next_check() {
    use MissedStep::*;
    let base = MissedClaim {
        unchanged: true,
        followup: Some(FollowupTarget {
            active_parent: true,
            ready_agent: true,
            blocking_interrupt: true,
        }),
        recovery: None,
        ready_append: None,
        interrupt: true,
        next_check: None,
    };
    assert_eq!(
        turn_missed_claim(MissedClaim {
            unchanged: false,
            ..base
        }),
        Changed
    );
    assert_eq!(turn_missed_claim(base), ReadRecovery);
    assert_eq!(
        turn_missed_claim(MissedClaim {
            recovery: Some(true),
            ..base
        }),
        Retired
    );
    let follow = MissedClaim {
        recovery: Some(false),
        ..base
    };
    assert_eq!(turn_missed_claim(follow), ReadClock);
    for (operation, timeout, message, outcome) in [
        (true, true, true, PreviousOperation),
        (false, true, true, TurnTimeout),
        (false, false, true, PreviousMessage),
        (false, false, false, LaneUnclaimed),
    ] {
        let ready_append = Some(AppendWait {
            operation,
            timeout,
            message,
        });
        assert_eq!(
            turn_missed_claim(MissedClaim {
                ready_append,
                ..follow
            }),
            outcome
        );
    }
    let next_check = Some(TurnClock {
        now: Some(5),
        deadline: Some(5),
    });
    assert_eq!(
        turn_missed_claim(MissedClaim {
            next_check,
            ..follow
        }),
        RecheckControl
    );
    let next_check = Some(TurnClock {
        now: Some(4),
        deadline: Some(5),
    });
    assert_eq!(
        turn_missed_claim(MissedClaim {
            next_check,
            ..follow
        }),
        Prepare
    );
    assert_eq!(
        turn_missed_claim(MissedClaim {
            interrupt: false,
            ..follow
        }),
        Prepare
    );
}

#[test]
fn memory_holds_messages_while_selecting_controls() {
    use MemoryScan::*;
    assert_eq!(
        turn_memory_scan(false, false, true, false, Some(false)),
        SkipWithHold
    );
    assert_eq!(
        turn_memory_scan(false, false, false, false, Some(false)),
        Skip
    );
    assert_eq!(turn_memory_scan(false, false, false, true, None), Readiness);
    assert_eq!(turn_memory_scan(false, false, true, true, None), Hold);
    assert_eq!(turn_memory_scan(true, false, false, true, Some(true)), Hold);
    assert_eq!(
        turn_memory_scan(false, true, false, false, Some(true)),
        Hold
    );
    assert_eq!(
        turn_memory_scan(true, false, false, false, Some(true)),
        Select
    );
    assert_eq!(
        turn_memory_scan(true, false, false, false, Some(false)),
        SkipWithHold
    );
    assert_eq!(
        turn_memory_scan(false, false, false, true, Some(true)),
        Select
    );
}

#[test]
fn approval_answer_uses_first_pending_request_without_a_wait_timer() {
    use ApprovalAnswer::*;
    assert_eq!(turn_answer(&[], "a"), Missing);
    assert_eq!(turn_answer(&[None], "a"), Missing);
    assert_eq!(turn_answer(&[Some("b")], "a"), Missing);
    assert_eq!(turn_answer(&[Some("a")], "a"), Resume(0));
    assert_eq!(
        turn_answer(&[Some("b"), Some("a"), Some("a")], "a"),
        KeepWaiting(1)
    );
    assert_eq!(turn_answer(&[Some("a"), Some("b")], "a"), KeepWaiting(0));
}

#[test]
fn prewrite_rollback_restores_only_the_same_active_turn() {
    use ApprovalRollback::*;
    assert_eq!(
        turn_approval_rollback(true, true, false, Some(7), 7),
        RestoreRequestAndStatus
    );
    assert_eq!(
        turn_approval_rollback(true, false, true, Some(7), 7),
        RestoreRequest
    );
    assert_eq!(
        turn_approval_rollback(false, true, false, Some(7), 7),
        RestoreStatus
    );
    assert_eq!(
        turn_approval_rollback(false, false, true, Some(7), 7),
        ApprovalRollback::None
    );
    assert_eq!(
        turn_approval_rollback(true, true, false, Some(8), 7),
        ApprovalRollback::None
    );
    assert_eq!(
        turn_approval_rollback(true, true, false, Option::None, 7),
        ApprovalRollback::None
    );
}

#[test]
fn renewal_stops_at_the_confirmed_cutoff() {
    use RenewStep::*;
    assert_eq!(turn_renew_step(0, 5, None), Stop);
    assert_eq!(turn_renew_step(2, 5, None), Attempt(2));
    assert_eq!(turn_renew_step(8, 5, None), Attempt(5));
    assert_eq!(
        turn_renew_step(2, 5, Some(RenewReply::Confirmed)),
        ReadConfirmation
    );
    assert_eq!(
        turn_renew_step(2, 5, Some(RenewReply::TimedOut)),
        ReadFailureTime
    );
    assert_eq!(
        turn_renew_step(2, 5, Some(RenewReply::Unavailable)),
        ReadFailureTime
    );
    assert_eq!(turn_renew_step(2, 5, Some(RenewReply::Refused)), ClaimLost);
}

#[test]
fn renewal_retry_cannot_extend_old_custody() {
    use RenewRetry::*;
    assert_eq!(turn_renew_retry(0, 7, 1), Stop(2));
    assert_eq!(turn_renew_retry(0, 7, u32::MAX), Stop(u32::MAX));
    assert_eq!(
        turn_renew_retry(3, 7, 2),
        Wait {
            failures: 3,
            nanos: 3
        }
    );
    assert_eq!(
        turn_renew_retry(9, 7, 2),
        Wait {
            failures: 3,
            nanos: 7
        }
    );
}

#[test]
fn issued_interrupt_requires_the_original_active_turn() {
    assert!(turn_issued_target("a", "a", false, Some(9), Some(9)));
    assert!(!turn_issued_target("a", "b", false, Some(9), Some(9)));
    assert!(!turn_issued_target("a", "a", true, Some(9), Some(9)));
    assert!(!turn_issued_target("a", "a", false, Some(9), Some(10)));
    assert!(!turn_issued_target("a", "a", false, None, None));
}

#[test]
fn only_admitted_bind_conflicts_sample_the_original_deadline() {
    use BindRetry::*;
    assert_eq!(turn_bind_retry(false, true, None), ReturnError);
    assert_eq!(turn_bind_retry(true, false, None), Refresh);
    assert_eq!(turn_bind_retry(true, true, None), ReadClock);
    for (now, deadline, expected) in [
        (Some(4), Some(5), Refresh),
        (Some(5), Some(5), ReturnError),
        (Some(6), Some(5), ReturnError),
        (None, Some(5), Refresh),
        (Some(6), None, Refresh),
    ] {
        let clock = TurnClock { now, deadline };
        assert_eq!(turn_bind_retry(true, true, Some(clock)), expected);
    }
}

#[test]
fn readiness_excludes_guarded_sources_and_shared_interrupt_pins() {
    use ReadinessProbe::*;
    for (probe, allowed) in [
        (Interrupt { interrupt: true }, true),
        (Interrupt { interrupt: false }, false),
        (Envelope { continuation: true, guarded: false }, false),
        (Envelope { continuation: false, guarded: true }, false),
        (Envelope { continuation: false, guarded: false }, true),
        (Target { interactive: false, interrupt: true }, true),
        (Target { interactive: true, interrupt: false }, true),
        (Target { interactive: false, interrupt: false }, false),
        (Pin { target: true, unique: true }, true),
        (Pin { target: false, unique: true }, false),
        (Pin { target: true, unique: false }, false),
        (Append { ordinary: true, startup: true }, false),
        (Append { ordinary: false, startup: false }, false),
        (Append { ordinary: true, startup: false }, true),
        (ReadyAppend { ready: true, active: true }, true),
        (ReadyAppend { ready: false, active: true }, false),
        (ReadyAppend { ready: true, active: false }, false),
    ] {
        assert_eq!(turn_readiness(probe), allowed);
    }
}

#[test]
fn guard_rechecks_authority_after_the_exact_snapshot() {
    use InputObservation::*;
    use InputStep::*;
    let dispatch = TurnDispatch {
        agent: "a",
        conversation: "c",
        generation: 2,
        turn: 3,
        operation: 8,
    };
    let row = TurnSnapshot {
        agent: "a",
        conversation: Some("c"),
        generation: Some(2),
        turn: Some(3),
        stop_requested: false,
        agent_live: true,
        capturing: false,
        parent_active: true,
        operation: Some(ObservedOperation {
            sequence: 8,
            turn: 3,
            generation: 2,
            dispatch_fenced: true,
        }),
    };
    assert_eq!(turn_input_guard(Snapshot(None)), Refuse);
    assert_eq!(turn_input_guard(Snapshot(Some(turn_send_allowed(dispatch, row)))), CheckFence);
    let replaced = TurnSnapshot { turn: Some(4), ..row };
    assert_eq!(turn_input_guard(Snapshot(Some(turn_send_allowed(dispatch, replaced)))), Refuse);
    assert_eq!(turn_input_guard(Fence(false)), Refuse);
    assert_eq!(turn_input_guard(Fence(true)), Send);
    for (continuation, unavailable, expected) in [
        (true, true, Unavailable),
        (false, true, Refuse),
        (true, false, Refuse),
        (false, false, Refuse),
    ] {
        let failure = Failure { continuation, unavailable };
        assert_eq!(turn_input_guard(failure), expected);
    }
}

#[test]
fn bind_preserves_authority_custody_and_expiry_order() {
    use BindGateStep::*;
    let claim = BindGate::Claim {
        needs_execution: true,
        execution: false,
        claimed: false,
    };
    assert_eq!(turn_bind_gate(claim), Authorization);
    let lane = |same_lease, order, execution, trigger| BindGate::Lane {
        same_lease,
        order,
        last_order: 2,
        execution,
        trigger,
    };
    assert_eq!(turn_bind_gate(lane(false, 2, true, true)), Corrupt);
    assert_eq!(turn_bind_gate(lane(true, 3, true, true)), Corrupt);
    assert_eq!(turn_bind_gate(lane(true, 2, true, true)), Execution);
    assert_eq!(turn_bind_gate(lane(true, 2, false, true)), Trigger);
    assert_eq!(turn_bind_gate(lane(true, 2, false, false)), Personal);
    let personal = BindGate::Personal {
        first: false,
        channel_actor: false,
        channel_source: false,
        owner: TurnOwner::Organization("a"),
        subject: "a",
    };
    assert_eq!(turn_bind_gate(personal), Conflict);
    let queue = |dispatched, expired, proposed, command, stopping| BindGate::Queue {
        guarded: true,
        before_restart: false,
        restarting: false,
        queued: true,
        dispatched,
        expired,
        agent: "a",
        proposed,
        command,
        stopping,
        blocked: false,
    };
    assert_eq!(turn_bind_gate(queue(true, true, "a", "a", false)), Conflict);
    assert_eq!(turn_bind_gate(queue(false, true, "b", "a", true)), Expired);
    assert_eq!(turn_bind_gate(queue(false, false, "b", "a", false)), Conflict);
    assert_eq!(turn_bind_gate(queue(false, false, "a", "b", false)), Conflict);
    assert_eq!(turn_bind_gate(queue(false, false, "a", "a", false)), InspectOperation);
}

#[test]
fn bind_requires_the_first_log_and_exact_payload_before_revision() {
    use BindWrite::*;
    let operation = ObservedOperation {
        sequence: 8,
        turn: 3,
        generation: 2,
        dispatch_fenced: true,
    };
    let header = |last, generation, first_log| BindEvidence::Header {
        last,
        generation,
        operation,
        fenced_at: "at",
        appended_at: "at",
        active: Some(3),
        first_log,
    };
    assert_eq!(turn_bind_write(header(u64::MAX, 1, false)), Corrupt);
    assert_eq!(turn_bind_write(header(6, 1, false)), Conflict);
    assert_eq!(turn_bind_write(header(7, 1, false)), WrongGeneration);
    assert_eq!(turn_bind_write(header(7, 2, false)), Conflict);
    assert_eq!(turn_bind_write(header(7, 2, true)), CheckTask);
    assert_eq!(turn_bind_write(BindEvidence::Task { matches: false }), Conflict);
    assert_eq!(turn_bind_write(BindEvidence::Task { matches: true }), CheckTarget);
    let payload = |intent, text, metadata, revision| BindEvidence::Payload {
        intent,
        text,
        metadata,
        revision,
    };
    assert_eq!(turn_bind_write(payload(false, true, true, 9)), Conflict);
    assert_eq!(turn_bind_write(payload(true, false, true, 9)), Conflict);
    assert_eq!(turn_bind_write(payload(true, true, false, u64::MAX)), Conflict);
    assert_eq!(turn_bind_write(payload(true, true, true, u64::MAX)), Corrupt);
    assert_eq!(turn_bind_write(payload(true, true, true, 9)), Write(10));
}

#[test]
fn drive_stops_at_cutoff_and_prioritizes_renewal_loss() {
    use DriveObservation::*;
    use DriveStep::*;
    assert_eq!(turn_drive::<u64>(Start { remaining: 0 }), Abort);
    assert_eq!(turn_drive::<u64>(Start { remaining: 1 }), Execute);
    for (renewal_ended, attempt, expected) in [
        (true, DriveAttempt::Completed(7), Retry),
        (true, DriveAttempt::Unobserved, Retry),
        (true, DriveAttempt::TimedOut, Retry),
        (false, DriveAttempt::Unobserved, Retry),
        (false, DriveAttempt::TimedOut, Retry),
        (false, DriveAttempt::Completed(7), Settle(7)),
    ] {
        assert_eq!(turn_drive(Poll { renewal_ended, attempt }), expected);
    }
}

#[test]
fn binding_requires_a_vacant_turn_and_the_expected_log() {
    use BindInputStep::*;
    let message = |has_turn, sequence, after, first_permits, second_log, metadata| BindInput::Message {
        ready: true,
        has_turn,
        undelivered: false,
        first_permits,
        targeted: false,
        sequence,
        turn: 9,
        after,
        latest: Some(3),
        second_log,
        metadata,
    };
    assert_eq!(turn_bind_input(message(true, u64::MAX, None, None, None, false)), Conflict);
    assert_eq!(turn_bind_input(message(false, 8, None, None, None, false)), CheckFirst);
    assert_eq!(turn_bind_input(message(false, 8, None, Some(false), None, false)), Conflict);
    assert_eq!(turn_bind_input(message(false, u64::MAX, None, Some(true), None, false)), Corrupt);
    assert_eq!(turn_bind_input(message(false, 8, Some(4), Some(true), None, false)), Conflict);
    assert_eq!(turn_bind_input(message(false, 8, Some(3), Some(true), None, false)), CheckSecond);
    assert_eq!(turn_bind_input(message(false, 8, Some(3), Some(true), Some(false), false)), Conflict);
    assert_eq!(turn_bind_input(message(false, 8, Some(3), Some(true), Some(true), true)), MessageWithMetadata);
    assert_eq!(turn_bind_input(message(false, 8, None, Some(true), Some(true), false)), Message);
    assert_eq!(turn_bind_input(BindInput::Answer { resolved: false }), Conflict);
    assert_eq!(turn_bind_input(BindInput::Answer { resolved: true }), Answer);
    assert_eq!(turn_bind_input(BindInput::Text { converted: false }), NotAdmissible);
    assert_eq!(turn_bind_input(BindInput::Text { converted: true }), Text);
}

#[test]
fn memory_reconciles_only_retained_work_and_publishes_changes_once() {
    use MemoryWork::*;
    use MemoryWorkStep as Step;
    assert_eq!(turn_memory_work(Lane { live: None }), Step::Skip);
    assert_eq!(turn_memory_work(Lane { live: Some(true) }), Step::Skip);
    assert_eq!(turn_memory_work(Lane { live: Some(false) }), Step::Scan);
    assert_eq!(turn_memory_work(Mutation { same_lease: false }), Step::Corrupt);
    assert_eq!(turn_memory_work(Mutation { same_lease: true }), Step::Update);
    assert_eq!(turn_memory_work(Release { revision: u64::MAX }), Step::Corrupt);
    assert_eq!(turn_memory_work(Release { revision: 8 }), Step::Release(9));
    assert_eq!(turn_memory_work(Refuse { startup: true }), Step::Stale);
    assert_eq!(turn_memory_work(Refuse { startup: false }), Step::Refuse);
    for (dispatched, terminal, expected) in [
        (false, false, Step::Return),
        (false, true, Step::Return),
        (true, true, Step::Return),
        (true, false, Step::Fold),
    ] {
        assert_eq!(turn_memory_work(Readback { dispatched, terminal }), expected);
    }
    assert_eq!(turn_memory_work(RetryAuthority { deferred: true }), Step::VerifyRetry);
    assert_eq!(turn_memory_work(RetryAuthority { deferred: false }), Step::Apply);
    assert_eq!(turn_memory_work(Evidence { changed: true }), Step::Publish);
    assert_eq!(turn_memory_work(Evidence { changed: false }), Step::Return);
}

#[test]
fn refusal_preserves_claim_custody_and_the_original_failure() {
    use RefusalStep::*;
    let claimed = |queued, dispatched| RefusalFacts::Claimed { queued, dispatched };
    assert_eq!(turn_refusal(claimed(true, true)), Conflict);
    assert_eq!(turn_refusal(claimed(true, false)), Record);
    let waiting = |valid_clock, expected, live| RefusalFacts::Unclaimed {
        valid_clock,
        expected,
        revision: 3,
        queued: true,
        dispatched: false,
        live,
    };
    assert_eq!(turn_refusal(waiting(false, 4, true)), Invalid);
    assert_eq!(turn_refusal(waiting(true, 4, false)), Stale);
    assert_eq!(turn_refusal(waiting(true, 3, true)), Stale);
    assert_eq!(turn_refusal(waiting(true, 3, false)), Record);
    let write = |timeout, expired, revision, precise, legacy_differs| RefusalFacts::Record {
        timeout,
        expired,
        revision,
        precise,
        legacy_differs,
    };
    assert_eq!(turn_refusal(write(true, false, u64::MAX, false, false)), Invalid);
    assert_eq!(turn_refusal(write(true, true, u64::MAX, false, false)), Corrupt);
    assert_eq!(turn_refusal(write(true, true, 3, false, false)), Write {
        revision: 4,
        precise: false,
        warn: false,
    });
    assert_eq!(turn_refusal(write(false, false, 3, true, true)), Write {
        revision: 4,
        precise: true,
        warn: true,
    });
}

#[test]
fn evidence_never_releases_a_successor_or_rewrites_a_replay() {
    use FoldStep::*;
    let snapshot = |previous, generation, terminal, active| FoldEvidence::Snapshot {
        agent: "a",
        claimed_agent: "a",
        last: 9,
        cursor: 9,
        fence_seen: true,
        turn_seen: true,
        same_dispatch: true,
        previous,
        closed_approval: false,
        live: true,
        generation,
        dispatched_generation: 1,
        terminal,
        message: true,
        active,
        turn: 3,
    };
    assert_eq!(turn_evidence(snapshot(Some(10), None, false, None)), Corrupt);
    assert_eq!(turn_evidence(snapshot(Some(9), None, false, None)), RuntimeLost);
    assert_eq!(turn_evidence(snapshot(Some(9), None, true, None)), Continue);
    assert_eq!(turn_evidence(snapshot(None, Some(1), false, None)), Corrupt);
    assert_eq!(turn_evidence(snapshot(None, Some(1), false, Some(3))), CheckApproval);
    let release = |terminal, delivered, same_claim| FoldEvidence::Release {
        terminal,
        delivered,
        same_claim,
    };
    assert_eq!(turn_evidence(release(false, false, true)), Retain);
    assert_eq!(turn_evidence(release(true, false, false)), ClearCommand);
    assert_eq!(turn_evidence(release(false, true, true)), ClearBoth);
    assert_eq!(turn_evidence(FoldEvidence::Publish { unchanged: true, revision: u64::MAX }), Unchanged);
    assert_eq!(turn_evidence(FoldEvidence::Publish { unchanged: false, revision: u64::MAX }), Corrupt);
    assert_eq!(turn_evidence(FoldEvidence::Publish { unchanged: false, revision: 4 }), Write(5));
}

#[test]
fn delivery_keeps_ambiguity_and_approval_distinct_from_completion() {
    use DeliveryStep::{Complete, Corrupt, Keep, PreWriteFailure, Resume, Wait};
    use LedgerDelivery::*;
    let decide = |previous, next, message, trigger, pending| {
        turn_delivery(previous, next, message, trigger, false, pending)
    };
    assert_eq!(decide(DispatchFenced, WriteConfirmed, false, false, false), Complete);
    assert_eq!(decide(DispatchFenced, RecoveryRequired, true, true, false), Wait);
    assert_eq!(decide(RecoveryRequired, WriteConfirmed, true, true, true), Keep);
    assert_eq!(decide(RecoveryRequired, WriteConfirmed, true, true, false), Resume);
    assert_eq!(decide(RecoveryRequired, PreWriteFailed, true, true, false), PreWriteFailure);
    assert_eq!(decide(WriteConfirmed, ExecutionObserved, false, false, false), Complete);
    assert_eq!(decide(ExecutionObserved, WriteConfirmed, false, false, false), Corrupt);
    assert_eq!(decide(WriteConfirmed, RuntimeLost, false, false, false), Corrupt);
    assert_eq!(decide(RecoveryRequired, RuntimeLost, false, false, false), DeliveryStep::RuntimeLost);
}

#[test]
fn runtime_loss_wins_over_interruption_in_both_orders() {
    use FinishStatus::*;
    use FinishStep::*;
    let loss = Some(FinishFailure::RuntimeLost);
    let other = Some(FinishFailure::Other);
    assert_eq!(turn_finish(Failed, Cancelled, loss, None), Keep);
    assert_eq!(turn_finish(Cancelled, Failed, None, loss), Apply);
    assert_eq!(turn_finish(Cancelled, Failed, None, other), Corrupt);
    assert_eq!(turn_finish(Failed, Cancelled, other, None), Corrupt);
    assert_eq!(turn_finish(Failed, Failed, other, loss), RetainFailure);
    assert_eq!(turn_finish(InProgress, Completed, None, None), Apply);
    assert_eq!(turn_finish(Completed, Failed, None, loss), Corrupt);
}

#[test]
fn lease_comparison_includes_all_identity_and_deadline_bytes() {
    let claim = TurnClaim {
        agent: "a",
        command: "i",
        holder: "h",
        fence: 3,
    };
    let held = TurnLease { claim, expires_at: "at" };
    assert!(turn_lease_matches(None, None));
    assert!(turn_lease_matches(Some(held), Some(held)));
    assert!(!turn_lease_matches(Some(held), None));
    assert!(!turn_lease_matches(None, Some(held)));
    for other in [
        TurnClaim { agent: "b", ..claim },
        TurnClaim { command: "j", ..claim },
        TurnClaim { holder: "q", ..claim },
        TurnClaim { fence: 4, ..claim },
    ] {
        assert!(!turn_lease_matches(Some(held), Some(TurnLease { claim: other, ..held })));
    }
    let changed = TurnLease { expires_at: "later", ..held };
    assert!(!turn_lease_matches(Some(held), Some(changed)));
    let drift = TurnLease { expires_at: "ax", ..held };
    assert!(!turn_lease_matches(Some(held), Some(drift)));
}

#[test]
fn log_binding_requires_the_exact_fence_origin_and_approval() {
    let fence = |sequence, kind, fenced| BindLog::Fence {
        sequence,
        expected: 7,
        kind,
        expected_kind: "interrupt",
        fenced,
    };
    assert!(turn_log_matches(fence(7, "interrupt", true)));
    assert!(!turn_log_matches(fence(8, "interrupt", true)));
    assert!(!turn_log_matches(fence(7, "steer", true)));
    assert!(!turn_log_matches(fence(7, "interrupt", false)));
    let start = |model, origin| BindLog::Start {
        turn: 8,
        expected: 8,
        model,
        expected_model: "model",
        origin,
        expected_origin: "command:i",
    };
    assert!(turn_log_matches(start(Some("model"), Some("command:i"))));
    assert!(!turn_log_matches(start(Some("model"), None)));
    assert!(!turn_log_matches(start(Some("model"), Some("command:j"))));
    assert!(!turn_log_matches(start(None, Some("command:i"))));
    let answer = |approval, decision| BindLog::Answer {
        approval,
        expected: "approval",
        decision,
        expected_decision: "allow",
    };
    assert!(turn_log_matches(answer("approval", "allow")));
    assert!(!turn_log_matches(answer("other", "allow")));
    assert!(!turn_log_matches(answer("approval", "deny")));
}

#[test]
fn payload_requires_exact_intent_text_and_ordered_metadata() {
    let intent = IntentFields {
        kind: "answer",
        value: Some("id"),
        decision: Some("allow"),
    };
    assert!(turn_payload_matches(BindPayload::Intent { expected: intent, observed: intent }));
    assert!(!turn_payload_matches(BindPayload::Intent {
        expected: intent,
        observed: IntentFields { decision: Some("deny"), ..intent },
    }));
    assert!(turn_payload_matches(BindPayload::Text { expected: None, observed: &[] }));
    assert!(turn_payload_matches(BindPayload::Text { expected: Some("text"), observed: &["text"] }));
    assert!(!turn_payload_matches(BindPayload::Text { expected: Some("text"), observed: &["text", "text"] }));
    let row = MetadataFields { turn: 3, items: &[("a", "1"), ("b", "2")] };
    let check = |observed: &[MetadataFields<'_>]| {
        turn_payload_matches(BindPayload::Metadata { expected: Some(row), observed })
    };
    assert!(check(&[row]));
    assert!(!check(&[row, row]));
    assert!(!check(&[MetadataFields { turn: 4, ..row }]));
    assert!(!check(&[MetadataFields { items: &[("a", "1"), ("b", "3")], ..row }]));
    assert!(!check(&[MetadataFields { items: &[("b", "2"), ("a", "1")], ..row }]));
}

#[test]
fn dispatch_evidence_requires_the_original_lease_and_publication() {
    let claim = TurnClaim { agent: "a", command: "i", holder: "h", fence: 2 };
    let dispatch = DispatchStamp {
        sequence: 8,
        turn: 3,
        generation: 2,
        fenced_at: "at",
        delivery: LedgerDelivery::DispatchFenced,
    };
    let key = EvidenceKey { claim, dispatch: Some(dispatch) };
    let held = EvidenceKey { claim, dispatch: None };
    assert!(turn_evidence_key(key, Some(key)));
    assert!(turn_evidence_key(held, Some(held)));
    assert!(evidence_key_matches(held, Some(held)));
    assert!(!evidence_key_matches(key, None));
    assert!(!evidence_key_matches(key, Some(held)));
    assert!(!turn_evidence_key(key, None));
    assert!(!turn_evidence_key(key, Some(held)));
    assert!(!turn_evidence_key(held, Some(EvidenceKey { claim: TurnClaim { fence: 3, ..claim }, ..held })));
    for changed in [
        DispatchStamp { sequence: 7, ..dispatch },
        DispatchStamp { turn: 4, ..dispatch },
        DispatchStamp { generation: 1, ..dispatch },
        DispatchStamp { fenced_at: "ax", ..dispatch },
        DispatchStamp { delivery: LedgerDelivery::WriteConfirmed, ..dispatch },
    ] {
        assert!(!turn_evidence_key(key, Some(EvidenceKey { dispatch: Some(changed), ..key })));
    }
}

#[test]
fn log_observation_requires_order_and_preserves_ambiguous_interrupts() {
    use LogStep::*;
    let entry = |cursor, sequence| LogObservation::Entry {
        sealed: false,
        agent: "a",
        expected: "a",
        cursor,
        sequence,
        valid_clock: true,
    };
    assert_eq!(turn_log_observation(entry(9, 10)), Advance);
    assert_eq!(turn_log_observation(entry(9, 11)), Corrupt);
    assert_eq!(turn_log_observation(entry(u64::MAX, 0)), Corrupt);
    let end = |turn, interrupted, delivery| LogObservation::End {
        turn,
        expected: 3,
        active: Some(3),
        message: false,
        interrupt: true,
        interrupted,
        failed: false,
        delivery,
    };
    assert_eq!(turn_log_observation(end(3, false, LedgerDelivery::RecoveryRequired)), Missed);
    assert_eq!(turn_log_observation(end(3, true, LedgerDelivery::DispatchFenced)), Ignore);
    assert_eq!(turn_log_observation(end(4, false, LedgerDelivery::RecoveryRequired)), Ignore);
    assert_eq!(turn_log_observation(end(3, false, LedgerDelivery::ExecutionObserved)), Ignore);
    let deferred = |sequence, at| LogObservation::Deferred {
        source: true,
        prewrite: true,
        prior: Some((8, "at")),
        sequence,
        at,
        expected: Some("detail"),
        detail: "detail",
    };
    assert_eq!(turn_log_observation(deferred(9, "at")), Deferred);
    assert_eq!(turn_log_observation(deferred(10, "at")), Ignore);
    assert_eq!(turn_log_observation(deferred(9, "ax")), Ignore);
}

#[test]
fn resolution_retains_the_first_failure_and_waits_for_all_approvals() {
    use ResolutionObservation::*;
    use ResolutionStep::*;
    assert_eq!(turn_resolution::<u64>(Approval { remaining: 0 }), Resume);
    assert_eq!(turn_resolution::<u64>(Approval { remaining: 1 }), Keep);
    assert_eq!(turn_resolution::<u64>(Approval { remaining: 2 }), Keep);
    assert_eq!(turn_resolution(Failure { retained: Some(7), fallback: 9 }), Record(7));
    assert_eq!(turn_resolution(Failure { retained: None, fallback: 9 }), Record(9));
}

#[test]
fn attachment_wait_preserves_the_append_fallback_only() {
    use AttachmentStep::*;
    assert_eq!(turn_attachment(false, true, None, 5), Immediate);
    assert_eq!(turn_attachment(true, false, None, 5), Control);
    assert_eq!(turn_attachment(true, true, None, 5), ReadDelay);
    assert_eq!(turn_attachment(true, true, Some(3), 5), Append(5));
    assert_eq!(turn_attachment(true, true, Some(5), 5), Append(5));
    assert_eq!(turn_attachment(true, true, Some(7), 5), Append(7));
}

#[test]
fn only_the_live_claim_can_change_the_nonterminal_row() {
    let claim = TurnClaim { agent: "a", command: "i", holder: "h", fence: 2 };
    let row = HeldCommand { agent: "a", command: "i", terminal: false, lease: Some((claim, Some(5))) };
    assert!(turn_held(row, claim, Some(4)));
    assert!(!turn_held(row, claim, Some(5)));
    assert!(!turn_held(row, claim, None));
    assert!(!turn_held(HeldCommand { terminal: true, ..row }, claim, Some(4)));
    assert!(!turn_held(HeldCommand { agent: "b", ..row }, claim, Some(4)));
    assert!(!turn_held(HeldCommand { command: "j", ..row }, claim, Some(4)));
    assert!(!turn_held(HeldCommand { lease: Some((claim, None)), ..row }, claim, Some(4)));
    assert!(!turn_held(HeldCommand { lease: None, ..row }, claim, Some(4)));
    assert!(!turn_held(row, TurnClaim { holder: "x", ..claim }, Some(4)));
    assert!(!turn_held(row, TurnClaim { fence: 3, ..claim }, Some(4)));
}

#[test]
fn cooldown_preserves_retry_and_queue_deadline_ties() {
    use PacingStep::*;
    let append = |now, deadline, admitted| PacingInput::Append {
        interactive_source: true,
        ordinary_actor: true,
        message: true,
        now,
        deadline,
        admitted,
    };
    assert_eq!(turn_pacing(append(Some(29), Some(121), Some(0))), OneSecond);
    assert_eq!(turn_pacing(append(Some(30), Some(121), Some(0))), FiveSeconds);
    assert_eq!(turn_pacing(append(Some(119), Some(121), Some(0))), FiveSeconds);
    assert_eq!(turn_pacing(append(Some(120), Some(121), Some(0))), Normal);
    assert_eq!(turn_pacing(append(Some(30), Some(30), Some(0))), Normal);
    assert_eq!(turn_pacing(append(Some(1), Some(31), Some(2))), Normal);
    assert_eq!(turn_pacing(append(None, Some(31), Some(2))), Normal);
    let cooldown = |interrupt, requested, remaining| PacingInput::Cooldown {
        interrupt,
        requested,
        remaining,
        control: 1,
    };
    assert_eq!(turn_pacing(cooldown(true, 4, 5)), Requested);
    assert_eq!(turn_pacing(cooldown(true, 5, 5)), Control);
    assert_eq!(turn_pacing(cooldown(true, 5, 0)), Remaining);
    assert_eq!(turn_pacing(cooldown(false, 5, 5)), Remaining);
}

#[test]
fn authority_checks_the_original_policy_and_source_before_input() {
    use AuthorityStep::*;
    assert_eq!(turn_authority(AuthorityCheck::Window { remaining: 0, credit: true }), Revalidate);
    assert_eq!(turn_authority(AuthorityCheck::Window { remaining: 1, credit: false }), Resource);
    assert_eq!(turn_authority(AuthorityCheck::Window { remaining: 1, credit: true }), Credit);
    assert_eq!(turn_authority(AuthorityCheck::Source { continuation: true, guard: false }), NotFound);
    assert_eq!(turn_authority(AuthorityCheck::Source { continuation: false, guard: true }), CheckSource);
    assert_eq!(turn_authority(AuthorityCheck::Source { continuation: false, guard: false }), ReadSnapshot);
    assert_eq!(turn_authority(AuthorityCheck::Revoked), NotFound);
    assert_eq!(turn_authority(AuthorityCheck::GuardTimeout), Unavailable);
    assert_eq!(turn_authority(AuthorityCheck::RenewalRequired), Unavailable);
    assert_eq!(turn_authority(AuthorityCheck::SnapshotTimeout), Revalidate);
    let original = PolicyStamp { sandbox: "s", created_at: "at", revision: 7 };
    assert_eq!(turn_authority(AuthorityCheck::Policy { original, current: original }), ReadScope);
    for current in [
        PolicyStamp { sandbox: "other", ..original },
        PolicyStamp { created_at: "ax", ..original },
        PolicyStamp { revision: 8, ..original },
    ] {
        assert_eq!(turn_authority(AuthorityCheck::Policy { original, current }), Conflict);
    }
    assert_eq!(turn_authority(AuthorityCheck::Scope { exact: false }), Conflict);
    assert_eq!(turn_authority(AuthorityCheck::Scope { exact: true }), CheckLineage);
    assert_eq!(turn_authority(AuthorityCheck::Lineage { exact: false, credit: true }), Conflict);
    assert_eq!(turn_authority(AuthorityCheck::Lineage { exact: true, credit: true }), Credit);
    assert_eq!(turn_authority(AuthorityCheck::Lineage { exact: true, credit: false }), Accept);
}

#[test]
fn scope_rejects_a_changed_owner_or_isolation() {
    let scope = TurnScope {
        sandbox: "s",
        agent: Some("a"),
        owner: TurnOwner::Person("x"),
        isolated: true,
    };
    assert!(turn_scope(scope, scope));
    assert!(!turn_scope(scope, TurnScope { owner: TurnOwner::Organization("x"), ..scope }));
    assert!(!turn_scope(scope, TurnScope { isolated: false, ..scope }));
    assert!(!turn_scope(scope, TurnScope { agent: None, ..scope }));
}

#[test]
fn lineage_preserves_parent_identity_and_allows_revision_advances() {
    let row = TurnLineage {
        agent: "a",
        created: "t",
        owner: "o",
        sandbox: "s",
        workspace: "w",
        worktree: "r",
        agent_revision: 1,
        workspace_id: "w",
        workspace_created: "t",
        workspace_revision: 2,
        worktree_id: "r",
        path: "p",
        branch: "b",
        base: "c",
        assigned: Some("a"),
        worktree_revision: 3,
    };
    let advanced = TurnLineage { agent_revision: 2, workspace_revision: 3, worktree_revision: 4, ..row };
    assert!(turn_lineage(Some(row), Some(advanced), true));
    assert!(!turn_lineage(Some(row), None, true));
    assert!(!turn_lineage(Some(row), Some(row), false));
    for changed in [
        TurnLineage { agent_revision: 0, ..row },
        TurnLineage { workspace_revision: 1, ..row },
        TurnLineage { worktree_revision: 2, ..row },
        TurnLineage { created: "new", ..row },
        TurnLineage { workspace_created: "new", ..row },
        TurnLineage { branch: "new", ..row },
        TurnLineage { assigned: None, ..row },
    ] {
        assert!(!turn_lineage(Some(row), Some(changed), true));
    }
}

#[test]
fn preparation_stops_at_the_deadline_and_preserves_rejections() {
    use PreparationStep::*;
    let row = |queued, dispatched, lease_until, now, deadline| {
        turn_preparation::<u64>(PreparationCheck::Row {
            queued, dispatched, lease_until, now, deadline,
        })
    };
    assert_eq!(row(true, false, Some(11), Some(10), Some(20)), Stop);
    assert_eq!(row(true, false, Some(10), Some(10), Some(20)), CheckAuthority);
    assert_eq!(row(true, false, None, Some(20), Some(20)), Stop);
    assert_eq!(row(true, false, None, None, Some(20)), CheckAuthority);
    assert_eq!(row(false, false, None, Some(10), Some(20)), Stop);
    assert_eq!(row(true, true, None, Some(10), Some(20)), Stop);
    let authority = |supplied, exact_revival| {
        turn_preparation::<u64>(PreparationCheck::Authority { supplied, exact_revival })
    };
    assert_eq!(authority(false, false), PrepareQueued);
    assert_eq!(authority(true, true), PrepareRevival);
    assert_eq!(authority(true, false), Corrupt);
    assert_eq!(turn_preparation(PreparationCheck::Outcome { rejection: Some(17) }), Reject(17));
    assert_eq!(turn_preparation::<u64>(PreparationCheck::Outcome { rejection: None }), Recheck);
    let delay = |channel_actor, channel_source, priority| {
        turn_preparation::<u64>(PreparationCheck::Delay { channel_actor, channel_source, priority })
    };
    assert_eq!(delay(true, true, 1), Fast);
    assert_eq!(delay(false, false, 0), Fast);
    assert_eq!(delay(true, false, 1), ReadAge);
    assert_eq!(delay(false, true, 1), ReadAge);
}

#[test]
fn claim_access_excludes_foreign_actors_and_previously_dispatched_work() {
    use ClaimAccessStep::*;
    let check = |owner, direct_subject, continuation| {
        turn_claim_access(ClaimAccess::Personal { caller: "a", owner, direct_subject, continuation })
    };
    let person = TurnOwner::Person("a");
    assert_eq!(check(person, Some("a"), false), ReadLease);
    assert_eq!(check(person, Some("b"), false), Forbidden);
    assert_eq!(check(person, None, false), Forbidden);
    assert_eq!(check(person, Some("a"), true), Forbidden);
    assert_eq!(check(TurnOwner::Organization("a"), Some("a"), false), Forbidden);
    assert_eq!(check(TurnOwner::Person("b"), Some("a"), false), Forbidden);
    assert_eq!(turn_claim_access(ClaimAccess::Source { allowed: false }), Forbidden);
    assert_eq!(turn_claim_access(ClaimAccess::Ledger { valid: false }), Corrupt);
    assert_eq!(turn_claim_access(ClaimAccess::Envelope { allowed: false }), Forbidden);
    assert_eq!(turn_claim_access(ClaimAccess::Lease { present: false }), Conflict);
    assert_eq!(turn_claim_access(ClaimAccess::Held { valid: false, dispatched: false }), Conflict);
    assert_eq!(turn_claim_access(ClaimAccess::Held { valid: true, dispatched: true }), Conflict);
    assert_eq!(turn_claim_access(ClaimAccess::Held { valid: true, dispatched: false }), Fund);
    assert_eq!(turn_claim_access(ClaimAccess::Effective { valid: true }), Execute);
    assert_eq!(turn_claim_access(ClaimAccess::Effective { valid: false }), Conflict);
}

#[test]
fn interrupt_preserves_status_first_send_and_dispatch_refusal_order() {
    use InterruptStep::*;
    let status = |mode, turn| turn_interrupt_gate(InterruptCheck::Status { mode, turn });
    assert_eq!(status(InterruptMode::Other, None), StatusConflict);
    assert_eq!(status(InterruptMode::Working, Some(0)), NoActiveTurn);
    assert_eq!(status(InterruptMode::WaitingApproval, None), NoActiveTurn);
    assert_eq!(status(InterruptMode::Working, Some(1)), RequestProof);
    assert_eq!(status(InterruptMode::WaitingApproval, Some(9)), RequestProof);
    let first = |delivery| turn_interrupt_gate(InterruptCheck::First { delivery });
    for state in [FirstSend::Queued, FirstSend::DispatchFenced, FirstSend::RecoveryRequired] {
        assert_eq!(first(Some(state)), FirstReserved);
    }
    for state in [FirstSend::WriteConfirmed, FirstSend::ExecutionObserved, FirstSend::Completed, FirstSend::Failed] {
        assert_eq!(first(Some(state)), CheckOperation);
    }
    assert_eq!(first(None), CheckOperation);
    let operation = |installing, dispatch| turn_interrupt_gate(InterruptCheck::Operation { installing, dispatch });
    let fenced = Some((LedgerDelivery::DispatchFenced, 4));
    let uncertain = Some((LedgerDelivery::RecoveryRequired, 7));
    assert_eq!(operation(true, fenced), StatusConflict);
    assert_eq!(operation(true, uncertain), StatusConflict);
    assert_eq!(operation(false, fenced), InProgress(4));
    assert_eq!(operation(false, uncertain), RecoveryRequired(7));
    assert_eq!(operation(false, None), CheckParent);
    assert_eq!(operation(false, Some((LedgerDelivery::WriteConfirmed, 9))), CheckParent);
}

#[test]
fn memory_dispatch_checks_policy_and_parent_before_audit() {
    use MemoryBindStep::*;
    assert_eq!(turn_memory_bind(MemoryBind::Start { claim: false }), Done);
    assert_eq!(turn_memory_bind(MemoryBind::Start { claim: true }), ReadCustody);
    assert_eq!(turn_memory_bind(MemoryBind::Custody { lane: true, agent: false }), Conflict);
    assert_eq!(turn_memory_bind(MemoryBind::Custody { lane: false, agent: true }), Conflict);
    assert_eq!(turn_memory_bind(MemoryBind::Custody { lane: true, agent: true }), ReadPolicy);
    assert_eq!(turn_memory_bind(MemoryBind::Policy { execution: true, policy: true }), ValidateExecution);
    assert_eq!(turn_memory_bind(MemoryBind::Policy { execution: false, policy: true }), ReadPersonal);
    assert_eq!(turn_memory_bind(MemoryBind::Policy { execution: false, policy: false }), ReadCommand);
    assert_eq!(turn_memory_bind(MemoryBind::Personal { sandbox: false, personal: None }), Conflict);
    assert_eq!(turn_memory_bind(MemoryBind::Personal { sandbox: true, personal: None }), Corrupt);
    assert_eq!(turn_memory_bind(MemoryBind::Personal { sandbox: true, personal: Some(false) }), Conflict);
    assert_eq!(turn_memory_bind(MemoryBind::Personal { sandbox: true, personal: Some(true) }), ReadCommand);
    assert_eq!(turn_memory_bind(MemoryBind::Parent { continuation: false, retained: false }), Bind);
    assert_eq!(turn_memory_bind(MemoryBind::Parent { continuation: true, retained: false }), Conflict);
    assert_eq!(turn_memory_bind(MemoryBind::Parent { continuation: true, retained: true }), ValidateParent);
    assert_eq!(turn_memory_bind(MemoryBind::Bound { execution: true }), Audit);
    assert_eq!(turn_memory_bind(MemoryBind::Bound { execution: false }), Done);
}

#[test]
fn reconciliation_hints_keep_the_exact_dispatch_and_streaming_prefix() {
    use ReconcileHintStep::*;
    let row = ReconcileHint {
        agent: "a", dispatch_agent: "a", live: true, working: true, generation: Some(5),
        dispatched_generation: 5, active_turn: Some(3), dispatched_turn: 3, cursor: 8, head: 8,
        delivery: LedgerDelivery::ExecutionObserved, terminal: false, in_progress: true,
        failure: false, leased: false, message: true, ordinary_append: true,
    };
    assert_eq!(turn_reconcile_hint(None), Read);
    assert_eq!(turn_reconcile_hint(Some(row)), Current);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 9, ..row })), Streaming);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 7, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { live: false, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { active_turn: None, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { active_turn: None, message: false, ..row })), Current);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { leased: true, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint {
        leased: true, delivery: LedgerDelivery::RecoveryRequired, ..row
    })), Current);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 9, working: false, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 9, ordinary_append: false, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 9, in_progress: false, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 9, generation: None, ..row })), Read);
    assert_eq!(turn_reconcile_hint(Some(ReconcileHint { head: 9, agent: "b", ..row })), Read);
}

#[test]
fn ownership_retries_only_a_stale_continuation_and_paces_live_work() {
    use OwnershipStep::*;
    assert_eq!(turn_ownership(OwnershipCheck::Scope { configured: true, needs_agent: false }), Ledger);
    assert_eq!(turn_ownership(OwnershipCheck::Scope { configured: false, needs_agent: true }), Ledger);
    assert_eq!(turn_ownership(OwnershipCheck::Scope { configured: true, needs_agent: true }), Acquire);
    let prompt = |owned, message, can_start| turn_ownership(OwnershipCheck::Prompt { owned, message, can_start });
    assert_eq!(prompt(true, true, None), CheckPrompt);
    assert_eq!(prompt(true, true, Some(false)), Cooldown);
    assert_eq!(prompt(true, true, Some(true)), Ready);
    assert_eq!(prompt(true, false, None), Ready);
    assert_eq!(prompt(false, true, None), Ready);
    let retry = |stale, configured, continuation| turn_ownership(OwnershipCheck::Reconcile { stale, configured, continuation });
    assert_eq!(retry(true, true, true), RetryOwned);
    assert_eq!(retry(true, false, true), UseResult);
    assert_eq!(retry(true, true, false), UseResult);
    assert_eq!(retry(false, true, true), UseResult);
    assert_eq!(turn_ownership(OwnershipCheck::Readback { missing: true, terminal: false }), Stop);
    assert_eq!(turn_ownership(OwnershipCheck::Readback { missing: false, terminal: true }), Stop);
    assert_eq!(turn_ownership(OwnershipCheck::Readback { missing: false, terminal: false }), Pace);
    assert_eq!(turn_ownership(OwnershipCheck::Refusal { available: true }), Write);
    assert_eq!(turn_ownership(OwnershipCheck::Refusal { available: false }), Wait);
}

#[test]
fn reconcile_head_releases_streaming_only_after_external_approval() {
    assert!(turn_reconcile_head(true, None));
    assert!(turn_reconcile_head(true, Some(false)));
    assert!(!turn_reconcile_head(true, Some(true)));
    for wait in [None, Some(false), Some(true)] {
        assert!(!turn_reconcile_head(false, wait));
    }
}

#[test]
fn acquisition_preserves_timeout_and_the_specific_refusal() {
    use AcquisitionReply::*;
    use AcquisitionStep::*;
    assert_eq!(turn_acquisition(Granted, Some("specific")), Owned);
    assert_eq!(turn_acquisition(TimedOut, Some("specific")), Wait("ownership_timeout"));
    for (reply, fallback) in [
        (Missing, "no_local_owner"),
        (Stale, "stale_authority"),
        (Incompatible, "incompatible_protocol"),
        (Invalid, "invalid_ownership_record"),
        (Unavailable, "ownership_unavailable"),
    ] {
        assert_eq!(turn_acquisition(reply, None), Wait(fallback));
        assert_eq!(turn_acquisition(reply, Some("specific")), Wait("specific"));
    }
}

#[test]
fn approval_wait_requires_an_open_turn_and_unresolved_started_work() {
    let registered = ApprovalWait { started_at_ms: None, resolved: false };
    let done = ApprovalWait { started_at_ms: Some(2), resolved: true };
    let pending = ApprovalWait { started_at_ms: Some(4), resolved: false };
    assert!(!turn_approval_wait(true, &[]));
    assert!(!turn_approval_wait(true, &[registered, done]));
    assert!(turn_approval_wait(true, &[pending]));
    assert!(turn_approval_wait(true, &[registered, done, pending]));
    assert!(turn_approval_wait(true, &[pending, done]));
    assert!(!turn_approval_wait(false, &[pending, done]));
}

#[test]
fn renewal_wakes_at_the_earlier_cutoff_and_retains_failure_counts() {
    use RenewalAction::*;
    let wake = |scheduled, remaining| turn_renew_schedule(RenewalObservation::Wake { scheduled, remaining });
    assert_eq!(wake(0, 0), Poll);
    assert_eq!(wake(0, 5), Poll);
    assert_eq!(wake(5, 5), SleepUntilScheduled);
    assert_eq!(wake(5, 6), SleepUntilScheduled);
    assert_eq!(wake(5, 4), SleepUntilCutoff);
    assert_eq!(wake(5, 0), SleepUntilCutoff);
    assert_eq!(turn_renew_schedule(RenewalObservation::Confirmed { failures: 0 }), Schedule);
    assert_eq!(turn_renew_schedule(RenewalObservation::Confirmed { failures: u32::MAX }), Recovered(u32::MAX));
    let transient = |reply| turn_renew_schedule(RenewalObservation::Transient { reply });
    assert_eq!(transient(RenewReply::TimedOut), Timeout);
    assert_eq!(transient(RenewReply::Unavailable), Unavailable);
    assert_eq!(transient(RenewReply::Refused), Stop);
    assert_eq!(transient(RenewReply::Confirmed), Stop);
}

#[test]
fn task_binding_preserves_the_exact_requirements_and_delivery_evidence() {
    let header = TaskPart::Header {
        task: "a", version: 1, turn: 7, verdict: "live", reason: None, history_incomplete: false,
    };
    let requirement = TaskPart::Requirement {
        id: "report", required: true, kind: "document", value: "a", revision: Some(2),
    };
    let step = TaskPart::Step { id: "a" };
    let delivery = TaskPart::Delivery { id: "report", answer: "a", delivery: "b", verified_at: "at" };
    let row = [header, requirement, step, delivery];
    assert!(turn_task_matches(&[], &[]));
    assert!(turn_task_matches(&[header], &[header]));
    assert!(turn_task_matches(&row, &row));
    assert!(!turn_task_matches(&row, &[]));
    assert!(!turn_task_matches(&row, &[header, step, requirement, delivery]));
    assert!(!turn_task_matches(&row, &[header, requirement, step, TaskPart::Delivery {
        id: "report", answer: "a", delivery: "b", verified_at: "later",
    }]));
    assert!(!turn_task_matches(&row, &[header, TaskPart::Requirement {
        id: "report", required: true, kind: "document", value: "a", revision: Some(3),
    }, step, delivery]));
    assert!(!turn_task_matches(&row, &[TaskPart::Header {
        task: "a", version: 1, turn: 7, verdict: "live", reason: None, history_incomplete: true,
    }, requirement, step, delivery]));
}

#[test]
fn interrupt_cutoff_requires_the_original_write_and_expired_lease() {
    use InterruptEvidence::*;
    use LedgerDelivery::*;
    let claim = TurnClaim { agent: "a", command: "c", holder: "w", fence: 2 };
    let retained = DispatchStamp { sequence: 6, turn: 4, generation: 3, fenced_at: "a", delivery: DispatchFenced };
    let operation = DispatchStamp { delivery: RecoveryRequired, ..retained };
    let ended = |now, lease, observation, active| turn_interrupt_evidence(Ended {
        interrupt: true, operation, retained, observed: RecoveryRequired, target: Some(4),
        status: FinishStatus::InProgress, failure: false, observation, lease, claim, now,
        expiry: Some(10), ready: true, active, runtime: Some(3), turn: Some(4),
    });
    assert!(ended(Some(10), claim, None, None));
    assert!(ended(Some(11), claim, Some(RecoveryRequired), None));
    assert!(!ended(Some(9), claim, None, None));
    assert!(!ended(None, claim, None, None));
    assert!(!ended(Some(10), TurnClaim { fence: 3, ..claim }, None, None));
    assert!(!ended(Some(10), claim, Some(WriteConfirmed), None));
    assert!(!ended(Some(10), claim, None, Some(5)));
    assert!(turn_interrupt_evidence(Missed { completed: true, delivery: WriteConfirmed, active: Some(5), turn: 4 }));
    assert!(!turn_interrupt_evidence(Missed { completed: true, delivery: WriteConfirmed, active: Some(4), turn: 4 }));
    assert!(!turn_interrupt_evidence(Missed { completed: false, delivery: WriteConfirmed, active: None, turn: 4 }));
    assert!(turn_interrupt_evidence(Verified { missed: false, status: Some(FinishStatus::InProgress) }));
    assert!(!turn_interrupt_evidence(Verified { missed: true, status: Some(FinishStatus::InProgress) }));
}

#[test]
fn deferred_source_keeps_first_refusal_and_bounded_retry_delay() {
    use DeferredAction::*;
    use DeferredSource::*;
    let retry = |allowed, now, stopping, ready, active, attempts, dispatch| turn_deferred(Retry {
        allowed, clock: TurnClock { now, deadline: Some(10) }, stopping, ready, active,
        attempts, limit: 256, dispatch,
    });
    assert_eq!(retry(false, Some(10), true, false, Some(4), 256, false), Revoked);
    assert_eq!(retry(true, Some(10), true, false, Some(4), 256, false), Expired);
    assert_eq!(retry(true, Some(9), true, true, None, 256, false), AgentUnavailable);
    assert_eq!(retry(true, Some(9), false, false, None, 256, false), AgentUnavailable);
    assert_eq!(retry(true, Some(9), false, true, Some(4), 256, false), AgentUnavailable);
    assert_eq!(retry(true, Some(9), false, true, None, 256, false), AuthorityUnavailable);
    assert_eq!(retry(true, Some(9), false, true, None, 0, false), Corrupt);
    for attempts in 0..256 {
        let expected = 2_u64.pow((attempts as u32 + 1).min(8)).min(300);
        assert_eq!(retry(true, Some(9), false, true, None, attempts, true), Requeue(expected));
    }
    assert_eq!(retry(true, None, false, true, None, 0, true), Requeue(2));
    for (retry, now, expected) in [
        (Some(10), Some(9), 1), (Some(10), Some(10), 0), (Some(10), Some(11), 0),
        (None, Some(10), 0), (Some(10), None, 0),
    ] {
        assert_eq!(turn_deferred(Remaining { retry, now }), Wait(expected));
    }
}

#[test]
fn worker_rechecks_pickup_custody_and_preserves_readiness_order() {
    use WorkerCheck::*;
    use WorkerStep::*;
    let pickup = |interrupt, status, dispatch, lease, now, deadline| turn_worker::<u8>(Pickup {
        interrupt, status, dispatch, lease, clock: TurnClock { now, deadline },
    });
    let live = Some(10);
    assert_eq!(pickup(true, FinishStatus::Queued, false, live, live, Some(11)), UsePickup);
    assert_eq!(pickup(true, FinishStatus::Queued, false, Some(11), live, Some(11)), Read);
    assert_eq!(pickup(true, FinishStatus::Queued, false, None, live, live), Read);
    assert_eq!(pickup(true, FinishStatus::Queued, true, None, live, Some(11)), Read);
    assert_eq!(pickup(false, FinishStatus::Queued, false, None, live, Some(11)), Read);
    assert_eq!(pickup(true, FinishStatus::Failed, false, None, live, Some(11)), Read);
    assert_eq!(pickup(true, FinishStatus::Queued, false, live, None, live), UsePickup);
    assert_eq!(turn_worker::<u8>(Identity { expected: "a", observed: "b" }), Corrupt);
    assert_eq!(turn_worker::<u8>(Missing { funding: true }), RecheckFunding);
    assert_eq!(turn_worker::<u8>(Missing { funding: false }), Stop);
    assert_eq!(turn_worker::<u8>(Retained { status: FinishStatus::Failed, dispatch: true }), Terminal);
    assert_eq!(turn_worker::<u8>(Retained { status: FinishStatus::InProgress, dispatch: true }), Reconcile);
    assert_eq!(turn_worker::<u8>(Deferred { delay: 2, expired: true }), CheckClaim);
    assert_eq!(turn_worker::<u8>(Deferred { delay: 2, expired: false }), Wait(2));
    assert_eq!(turn_worker::<u8>(Awaiting { status: FinishStatus::Queued, dispatch: false, lease: live, now: live }), CheckOwner);
    assert_eq!(turn_worker::<u8>(Owner { followup: true, interrupt: false, expired: true, configured: true }), CheckReadiness);
    assert_eq!(turn_worker::<u8>(Adoption { ready: false, deferred: false }), Cooldown);
    assert_eq!(turn_worker::<u8>(Readiness { expired: true }), Timeout);
    assert_eq!(turn_worker::<u8>(Checked { reply: WorkerReadiness::WaitingForAttachment }), WaitForTurn);
    assert_eq!(turn_worker::<u8>(Checked { reply: WorkerReadiness::WaitingForActiveTurn }), WaitForTurn);
    assert_eq!(turn_worker::<u8>(Checked { reply: WorkerReadiness::NeedsPreparation }), Prepare);
    assert_eq!(turn_worker::<u8>(Checked { reply: WorkerReadiness::Retry }), Retry);
    assert_eq!(turn_worker(Checked { reply: WorkerReadiness::Reject(7) }), Reject(7));
    assert_eq!(turn_worker::<u8>(Authority { revival: true }), Corrupt);
    assert_eq!(turn_worker::<u8>(Scope { available: false }), Cooldown);
    assert_eq!(turn_worker::<u8>(Scope { available: true }), Drive);
}

#[test]
fn readback_requires_the_original_receipt_and_entire_command() {
    let original = (7, "envelope", Some("edited"));
    let changed = (7, "changed", Some("edited"));
    let receipt = |observed, actual_admission, actual_order, actual_cursor| turn_readback(
        ReadbackPair::Receipt {
            original: &original, observed, admitted: "at", actual_admission,
            order: 8, actual_order, cursor: 4, actual_cursor,
        },
        |a, b| a == b,
    );
    assert!(receipt(&original, "at", 8, 4));
    assert!(!receipt(&changed, "at", 8, 4));
    assert!(!receipt(&original, "later", 8, 4));
    assert!(!receipt(&original, "at", 7, 4));
    assert!(!receipt(&original, "at", 8, 5));
    let row = |observed, actual_key, actual_revision, actual_target| turn_readback(
        ReadbackPair::Command {
            original: &original, observed, key: "key", actual_key, revision: 9, actual_revision,
            target: Some(3), actual_target,
        },
        |a, b| a == b,
    );
    assert!(row(&original, "key", 9, Some(3)));
    assert!(!row(&changed, "key", 9, Some(3)));
    assert!(!row(&original, "other", 9, Some(3)));
    assert!(!row(&original, "key", 10, Some(3)));
    assert!(!row(&original, "key", 9, None));
    assert!(!row(&original, "key", 9, Some(4)));
    assert!(!row(&(7, "envelope", None), "key", 9, Some(3)));
}

#[test]
fn verified_observations_preserve_exact_failure_and_stream_custody() {
    use Verification::*;
    use VerificationStep::*;
    let key = EvidenceKey {
        claim: TurnClaim { agent: "a", command: "c", holder: "w", fence: 2 },
        dispatch: Some(DispatchStamp {
            sequence: 3, turn: 4, generation: 1, fenced_at: "at", delivery: LedgerDelivery::DispatchFenced,
        }),
    };
    let status = |agent, last, fence_seen, turn_seen, observed, previous, deferred| turn_verification(Status {
        agent, last, cursor: 6, fence_seen, turn_seen, expected: key, observed, previous, deferred,
    });
    assert_eq!(status("a", 6, true, true, Some(key), Some(6), false), Verified);
    assert_eq!(status("b", 6, true, true, Some(key), Some(6), false), Corrupt);
    assert_eq!(status("a", 5, true, true, Some(key), None, false), Corrupt);
    assert_eq!(status("a", 6, false, true, Some(key), None, false), Corrupt);
    assert_eq!(status("a", 6, true, false, Some(key), None, false), Corrupt);
    assert_eq!(status("a", 6, true, true, None, None, false), Corrupt);
    assert_eq!(status("a", 6, true, true, Some(key), Some(7), false), Corrupt);
    assert_eq!(status("a", 6, true, true, Some(key), None, true), Corrupt);
    let terminal = |stored, recorded, observation| turn_verification(Terminal {
        status: FinishStatus::Failed, stored, failure: Some((1, "at")), recorded,
        delivery: LedgerDelivery::RuntimeLost, observation,
    });
    let failed = FinishStatus::Failed;
    let lost = Some(LedgerDelivery::RuntimeLost);
    assert_eq!(terminal(failed, Some((1, "at")), lost), Match);
    assert_eq!(terminal(failed, Some((1, "later")), lost), Mismatch);
    assert_eq!(terminal(failed, Some((2, "at")), lost), Mismatch);
    assert_eq!(terminal(failed, None, lost), Mismatch);
    assert_eq!(terminal(failed, Some((1, "at")), None), Mismatch);
    assert_eq!(terminal(FinishStatus::Cancelled, Some((1, "at")), lost), Mismatch);
    assert_eq!(turn_verification(Prefix { message: true, first: false, sequence: 0, turn: 1 }), Corrupt);
    assert_eq!(turn_verification(Prefix { message: true, first: false, sequence: 3, turn: 4 }), Start(2));
    assert_eq!(turn_verification(Pending { status: FinishStatus::Completed }), Retain);
    assert_eq!(turn_verification(Pending { status: FinishStatus::InProgress }), Apply);
}

#[test]
fn pinned_profile_includes_ordered_skills_and_original_content() {
    let first = ProfileSkill { source: 0, id: "first", version: None };
    let second = ProfileSkill { source: 0, id: "second", version: Some("1") };
    let skills = [first, second];
    let profile = TurnProfile {
        id: "agent", revision: 1, digest: "digest", isolated: true, model: Some("model"),
        effort: 3, permission: 0, prompt: "text", skills: &skills,
    };
    assert!(turn_profile(profile, profile));
    assert!(!turn_profile(profile, TurnProfile { id: "other", ..profile }));
    assert!(!turn_profile(profile, TurnProfile { revision: 2, ..profile }));
    assert!(!turn_profile(profile, TurnProfile { digest: "other", ..profile }));
    assert!(!turn_profile(profile, TurnProfile { isolated: false, ..profile }));
    assert!(!turn_profile(profile, TurnProfile { model: Some("other"), ..profile }));
    assert!(!turn_profile(profile, TurnProfile { effort: 2, ..profile }));
    assert!(!turn_profile(profile, TurnProfile { permission: 1, ..profile }));
    assert!(!turn_profile(profile, TurnProfile { prompt: "other", ..profile }));
    assert!(!turn_profile(profile, TurnProfile { skills: &[second, first], ..profile }));
    assert!(!turn_profile(profile, TurnProfile {
        skills: &[first, ProfileSkill { version: Some("2"), ..second }], ..profile
    }));
    assert!(!turn_profile(profile, TurnProfile {
        skills: &[ProfileSkill { source: 1, ..first }, second], ..profile
    }));
}

#[test]
fn execution_authority_keeps_actor_owner_and_grant_distinct() {
    use ExecutionProof::*;
    let validate = |valid, api, ui, sandbox, binding_only, binding, subject, delegated, delegation_authority| {
        turn_execution_proof(Actor {
            valid, api, ui, sandbox, binding_only, binding, subject, caller: "a", delegated,
            delegation_authority,
        })
    };
    assert!(validate(true, true, false, false, true, true, Some("a"), false, false));
    assert!(validate(true, false, true, true, false, false, Some("a"), false, false));
    assert!(!validate(false, true, false, true, false, false, Some("a"), false, false));
    assert!(!validate(true, false, false, true, false, false, Some("a"), false, false));
    assert!(!validate(true, true, false, true, false, false, Some("b"), false, false));
    assert!(!validate(true, false, true, false, true, true, Some("a"), false, false));
    assert!(!validate(true, true, false, true, false, false, Some("a"), true, false));
    assert!(validate(true, true, false, true, false, false, Some("a"), true, true));
    assert!(!validate(true, false, true, true, false, false, Some("a"), true, true));
    let owner = TurnOwner::Person("a");
    assert!(turn_execution_proof(Personal { owner, caller: "a", delegated: false }));
    assert!(!turn_execution_proof(Personal { owner, caller: "a", delegated: true }));
    assert!(!turn_execution_proof(Owner { scope: owner, envelope: TurnOwner::Organization("a") }));
    assert!(!turn_execution_proof(Owner { scope: owner, envelope: TurnOwner::Person("b") }));
    assert!(turn_execution_proof(Grant { admits: false, interrupts: true }));
    assert!(!turn_execution_proof(Grant { admits: false, interrupts: false }));
    assert!(turn_execution_proof(Guild { valid: true, launch: true, message: true, interrupt: false }));
    assert!(!turn_execution_proof(Guild { valid: true, launch: false, message: true, interrupt: false }));
    assert!(turn_execution_proof(Binding { proof: true, binding: true, launch: false, guild: true }));
    assert!(!turn_execution_proof(Binding { proof: false, binding: true, launch: false, guild: false }));
    assert!(!turn_execution_proof(Binding { proof: false, binding: false, launch: true, guild: false }));
    assert!(turn_execution_proof(Binding { proof: false, binding: false, launch: true, guild: true }));
}

#[test]
fn approval_timeout_is_open_only_when_dormant_or_armed() {
    use ApprovalDisposition::*;
    assert!(turn_timeout_open(Dormant));
    assert!(turn_timeout_open(Armed));
    assert!(!turn_timeout_open(Terminal));
    assert!(!turn_timeout_open(Superseded));
}

#[test]
fn retained_work_refuses_inconsistent_custody_and_observation() {
    let claim = RetainedClaim { identity: TurnClaim { agent: "a", command: "c", holder: "w", fence: 1 },
        holder_has_text: true };
    let dispatch = RetainedDispatch { claim, sequence: 3, turn: 4, generation: 2, timestamp: Some(10) };
    let exact = RetainedWork { agent: "a", command: "c", status: FinishStatus::InProgress, observation: Some(3),
        lease: Some((claim, Some(12))), dispatch: Some(dispatch), failure: None };
    assert!(turn_retained_work(exact));
    assert!(!turn_retained_work(RetainedWork { observation: Some(2), ..exact }));
    assert!(!turn_retained_work(RetainedWork { dispatch: None, ..exact }));
    assert!(!turn_retained_work(RetainedWork { status: FinishStatus::Queued, ..exact }));
    assert!(!turn_retained_work(RetainedWork { status: FinishStatus::Cancelled, ..exact }));
    assert!(!turn_retained_work(RetainedWork { lease: Some((claim, None)), ..exact }));
    assert!(!turn_retained_work(RetainedWork { failure: Some(None), ..exact }));
    assert!(!turn_retained_work(RetainedWork { dispatch: Some(RetainedDispatch { generation: 0, ..dispatch }), ..exact }));
    assert!(!turn_retained_work(RetainedWork { dispatch: Some(RetainedDispatch { timestamp: None, ..dispatch }), ..exact }));
    assert!(!turn_retained_work(RetainedWork { lease: Some((RetainedClaim { holder_has_text: false, ..claim }, Some(12))), ..exact }));
}

#[test]
fn retained_attempts_preserve_monotonic_original_positions_and_retry_window() {
    let row = RetainedAttempt {
        claim: TurnClaim { agent: "a", command: "c", holder: "w", fence: 1 },
        generation: 2, delivery: LedgerDelivery::DispatchFenced,
        operation: 3, turn: 4, cursor: 5, fingerprint: "hash",
        fenced_at: Some(10), failed_at: Some(10), retry_at: Some(310),
    };
    let second = RetainedAttempt { operation: 6, turn: 7, cursor: 8, ..row };
    fn check(attempts: &[RetainedAttempt<'_>], continuation: bool, limit: usize, current_operation: Option<u64>) -> bool {
        turn_attempt_history(AttemptHistory {
            agent: "a", command: "c", fingerprint: "hash", attempts, continuation, limit, current_operation,
        })
    }
    assert!(check(&[row, second], true, 2, Some(9)));
    assert!(!check(&[row, second], true, 2, Some(8)));
    assert!(!check(&[row, second], true, 1, None));
    assert!(!check(&[row], false, 2, None));
    assert!(!check(&[second, row], true, 2, None));
    assert!(!check(&[RetainedAttempt { operation: u64::MAX, turn: 0, ..row }], true, 2, None));
    assert!(!check(&[RetainedAttempt { retry_at: Some(311), ..row }], true, 2, None));
    assert!(!check(&[RetainedAttempt { retry_at: Some(10), ..row }], true, 2, None));
    assert!(!check(&[RetainedAttempt { failed_at: None, ..row }], true, 2, None));
    assert!(!check(&[RetainedAttempt { fingerprint: "wrong", ..row }], true, 2, None));
    assert!(check(&[], false, 2, None));
}

#[test]
fn retained_record_preserves_exact_header_and_source_lifetime() {
    use RetainedRecord::*;
    let key = [b'a'; 64];
    fn lifetime(key: &[u8], revision: u64, admission: Option<u64>, deadline: Option<u64>, source_expiry: Option<u64>) -> bool {
        turn_retained_record(Lifetime { key, revision, admission, deadline, source_expiry })
    }
    assert!(lifetime(&key, 1, Some(1), Some(86_401), Some(86_401)));
    assert!(!lifetime(&key, 1, Some(1), Some(86_401), Some(86_400)));
    assert!(!lifetime(&key, 1, Some(1), Some(86_402), Some(90_000)));
    assert!(lifetime(&key, 1, Some(1), Some(86_402), None));
    assert!(!lifetime(&key, 1, Some(10), Some(10), None));
    assert!(!lifetime(&key, 1, None, Some(10), None));
    assert!(!lifetime(&key, 0, Some(1), Some(10), None));
    let mut uppercase = key;
    uppercase[63] = b'A';
    assert!(!lifetime(&uppercase, 1, Some(1), Some(10), None));
    assert!(!lifetime(&key[..63], 1, Some(1), Some(10), None));
    assert!(retained_key_matches(&key));
    assert!(!retained_key_matches(&key[..63]));
    assert!(!retained_key_matches(&[b'f'; 65]));
    assert!(!retained_key_matches(&uppercase));
    assert!(turn_retained_record(Fingerprint { stored: "before", canonical: "before" }));
    assert!(!turn_retained_record(Fingerprint { stored: "before", canonical: "after" }));
    assert!(!turn_retained_record(Receipt { order: 1, admission: None, message: false, response: None }));
    assert!(!turn_retained_record(Receipt { order: 1, admission: Some(1), message: true, response: Some("") }));
    assert!(turn_retained_record(Receipt { order: 1, admission: Some(1), message: false, response: None }));
}

#[test]
fn execution_retains_original_parent_turn_and_attachment() {
    use TurnExecution::*;
    use TurnExecutionStep::*;
    let parent = |checkpoint, claimed, phase, operation| turn_execution(Parent { checkpoint, claimed, phase, operation });
    assert_eq!(parent(true, true, TurnParentPhase::Other, None), Checkpoint);
    assert_eq!(parent(false, true, TurnParentPhase::Paused, None), Status);
    assert_eq!(parent(false, false, TurnParentPhase::Paused, None), Queue);
    assert_eq!(parent(false, false, TurnParentPhase::Transition, None), ReadOperation);
    assert_eq!(parent(false, false, TurnParentPhase::Transition, Some(false)), CorruptParent);
    assert_eq!(parent(false, false, TurnParentPhase::Transition, Some(true)), Queue);
    assert_eq!(parent(false, true, TurnParentPhase::Active, None), Ready);
    assert_eq!(turn_execution(ParentIdentity { agent_parent: "p", agent_owner: "a", parent: Some(("p", "a")) }), ExactParent);
    assert_eq!(turn_execution(ParentIdentity { agent_parent: "p", agent_owner: "a", parent: Some(("a", "p")) }), CorruptParent);
    assert_eq!(turn_execution(First { delivery: Some(FirstSend::Completed), dispatch_only: false }), Ready);
    assert_eq!(turn_execution(First { delivery: Some(FirstSend::WriteConfirmed), dispatch_only: false }), Reserved);
    assert_eq!(turn_execution(First { delivery: Some(FirstSend::WriteConfirmed), dispatch_only: true }), Ready);
    assert_eq!(turn_execution(First { delivery: Some(FirstSend::RecoveryRequired), dispatch_only: true }), Reserved);
    assert_eq!(turn_execution(Dispatch { installing: true, delivery: Some((LedgerDelivery::DispatchFenced, 2)) }), Status);
    assert_eq!(turn_execution(Dispatch { installing: false, delivery: Some((LedgerDelivery::DispatchFenced, 2)) }), DispatchInProgress(2));
    assert_eq!(turn_execution(Dispatch { installing: false, delivery: Some((LedgerDelivery::RecoveryRequired, 3)) }), DispatchRecovery(3));
    assert_eq!(turn_execution(Active { permitted: false, turn: Some(4) }), Status);
    assert_eq!(turn_execution(Active { permitted: true, turn: Some(0) }), NoActiveTurn);
    assert_eq!(turn_execution(Active { permitted: true, turn: Some(4) }), ActiveTurn(4));
    assert_eq!(turn_execution(Predecessor { expected: None, observed: None }), Ready);
    assert_eq!(turn_execution(Predecessor { expected: None, observed: Some(4) }), PreviousTurnConflict);
    let conversation = Some(RuntimeConversation { id: " retained ", has_text: true });
    assert_eq!(turn_execution(Runtime { conversation, generation: Some(3) }), Target(" retained ", 3));
    assert_eq!(turn_execution(Runtime { conversation, generation: Some(0) }), MissingGeneration);
    assert_eq!(turn_execution(Runtime { conversation: None, generation: Some(3) }), MissingConversation);
    for reply in [AttachmentReply::NotFound, AttachmentReply::StaleGeneration] {
        assert_eq!(turn_execution(Attachment { claimed: true, reply }), RecoverAttachment);
        assert_eq!(turn_execution(Attachment { claimed: false, reply }), RuntimeUnavailable);
    }
    assert_eq!(turn_execution(Attachment { claimed: true, reply: AttachmentReply::Unavailable }), RuntimeUnavailable);
    assert_eq!(turn_execution(Prompt { phase: PromptPhase::Paused, linear: false }), Ready);
    assert_eq!(turn_execution(Prompt { phase: PromptPhase::Paused, linear: true }), Status);
    assert_eq!(turn_execution(Message { phase: PromptPhase::Ready, queues: false, funded: true, metadata: true, task: true }), Bind);
    assert_eq!(turn_execution(Message { phase: PromptPhase::Paused, queues: false, funded: true, metadata: true, task: true }), Checkpoint);
    assert_eq!(turn_execution(Message { phase: PromptPhase::Ready, queues: true, funded: false, metadata: false, task: true }), MetadataUnsupported);
    assert_eq!(turn_execution(BindReply { conflict: true }), RetryBind);
    assert_eq!(turn_execution(BindReply { conflict: false }), ReturnError);
}

#[test]
fn completed_entry_requires_the_actual_completion_variant() {
    #[derive(PartialEq)]
    enum LogKind {
        Completed(u64),
        Failed(u64),
        Interrupted(u64),
        Usage(Option<u64>),
    }

    let completed = std::mem::discriminant(&LogKind::Completed(999));
    let observe = |kind| {
        let tag = std::mem::discriminant(&kind);
        let sequence = match kind {
            LogKind::Completed(sequence) | LogKind::Failed(sequence) | LogKind::Interrupted(sequence) => Some(sequence),
            LogKind::Usage(sequence) => sequence,
        };
        turn_completed_entry("original Agent", sequence, &tag, &completed, |one, other| one == other)
    };
    assert_eq!(observe(LogKind::Completed(7)), Some(("original Agent", 7)));
    assert_eq!(observe(LogKind::Completed(0)), Some(("original Agent", 0)));
    assert_eq!(observe(LogKind::Failed(7)), None);
    assert_eq!(observe(LogKind::Interrupted(7)), None);
    assert_eq!(observe(LogKind::Usage(Some(7))), None);
    assert_eq!(observe(LogKind::Usage(None)), None);
}

#[test]
fn continuation_requires_exact_parent_fields_and_bounded_proof() {
    let fingerprint = [b'a'; 64];
    let header = |parent, response, digest, binding, source, expiry, artifact, object| {
        turn_continuation_validation(ContinuationValidation::Header {
            parent,
            response,
            fingerprint: digest,
            binding_generation: binding,
            source_generation: source,
            source_expiry: expiry,
            artifact,
            proof_object: object,
        })
    };
    assert!(header("parent", "response", &fingerprint, 1, None, 1, b" ", true));
    assert!(header("parent", "response", &fingerprint, 1, Some(1), 1, "ƅ".as_bytes(), true));
    assert!(!header("", "response", &fingerprint, 1, None, 1, b"x", true));
    assert!(!header("parent", "", &fingerprint, 1, None, 1, b"x", true));
    assert!(!header("parent", "response", &[b'A'; 64], 1, None, 1, b"x", true));
    assert!(!header("parent", "response", &fingerprint, 0, None, 1, b"x", true));
    assert!(!header("parent", "response", &fingerprint, 1, Some(0), 1, b"x", true));
    assert!(!header("parent", "response", &fingerprint, 1, None, 0, b"x", true));
    assert!(!header("parent", "response", &fingerprint, 1, None, 1, b"", true));
    assert!(!header("parent", "response", &fingerprint, 1, None, 1, &[b'x'; 129], true));
    for artifact in ["\0", "\u{7f}", "\u{85}", "\u{9f}"] {
        assert!(!header("parent", "response", &fingerprint, 1, None, 1, artifact.as_bytes(), true));
    }
    assert!(!header("parent", "response", &fingerprint, 1, None, 1, b"x", false));
    for (encoded, expected) in [(None, false), (Some(16_384), true), (Some(16_385), false)] {
        assert_eq!(turn_continuation_validation(ContinuationValidation::Encoded(encoded)), expected);
    }
}

#[test]
fn canonical_header_keeps_legacy_predecessors_and_exact_refusals() {
    use CanonicalInput::*;
    use CanonicalRefusal::{InterruptedTurn, PreviousTurn, SteerEvent, SteerTask};

    for entries in [&[][..], &[(64, 512); 16][..]] {
        assert_eq!(turn_canonical_command(Metadata(entries)), Ok(()));
    }
    for invalid in [&[(1, 1); 17][..], &[(65, 512)][..], &[(64, 513)][..]] {
        assert_eq!(turn_canonical_command(Metadata(invalid)), Err(CanonicalRefusal::Metadata));
    }

    let max = i64::MAX as u64;
    for order in [CanonicalOrder::Append, CanonicalOrder::At(None),
        CanonicalOrder::At(Some(u64::MAX)), CanonicalOrder::Latest(max), CanonicalOrder::Interrupted(max)]
    {
        assert_eq!(turn_canonical_command(Order(order)), Ok(()));
    }
    assert_eq!(turn_canonical_command(Order(CanonicalOrder::At(Some(0)))), Err(PreviousTurn));
    for invalid in [0, max + 1] {
        assert_eq!(turn_canonical_command(Order(CanonicalOrder::Latest(invalid))), Err(PreviousTurn));
        assert_eq!(turn_canonical_command(Order(CanonicalOrder::Interrupted(invalid))), Err(InterruptedTurn));
    }

    assert_eq!(turn_canonical_command(Steer { task: false, external: false }), Ok(()));
    assert_eq!(turn_canonical_command(Steer { task: true, external: true }), Err(SteerTask));
    assert_eq!(turn_canonical_command(Steer { task: false, external: true }), Err(SteerEvent));
}

#[test]
fn answer_context_retains_only_the_explicit_original_decimal() {
    use AnswerContextCheck::*;
    use AnswerContextStep::*;

    assert_eq!(turn_answer_context(Stored { answer: None, predecessor: None }), Absent);
    assert_eq!(turn_answer_context(Stored { answer: Some("12"), predecessor: None }), Invalid);
    assert_eq!(turn_answer_context(Stored { answer: Some("12"), predecessor: Some(7) }),
        Parse { turn: 7, value: "12" });
    assert_eq!(turn_answer_context(Decimal { stored: "invalid", decoded: None }), Invalid);
    assert_eq!(turn_answer_context(Decimal { stored: "12", decoded: Some((12, "12")) }), Validate(12));
    for stored in ["012", "+12", "12 ", "13"] {
        assert_eq!(turn_answer_context(Decimal { stored, decoded: Some((12, "12")) }), Invalid);
    }
}

#[test]
fn claimed_ledger_returns_the_original_claim_and_effective_command() {
    use ClaimedLedger::*;
    use ClaimedLedgerRefusal::*;

    assert_eq!(turn_claimed_ledger::<(), u8>(Validated { validation: Ok(()), value: () }), Ok(()));
    assert_eq!(turn_claimed_ledger::<(), u8>(Validated { validation: Err(1), value: () }), Err(Corrupt));
    assert_eq!(turn_claimed_ledger::<String, u8>(Lease(None)), Err(Conflict));
    let first = String::from("retained claim");
    let claim = turn_claimed_ledger::<&String, u8>(Lease(Some(&first))).unwrap();
    assert!(std::ptr::eq(claim, &first));
    assert_eq!(turn_claimed_ledger::<&String, u8>(Held { validation: Ok(()), claim, dispatched: true }), Err(Conflict));
    assert_eq!(turn_claimed_ledger::<&String, u8>(Held { validation: Err(2), claim, dispatched: false }), Err(Conflict));
    assert_eq!(turn_claimed_ledger::<&String, u8>(Held { validation: Ok(()), claim, dispatched: false }), Ok(&first));
    assert_eq!(turn_claimed_ledger::<String, u8>(Effective(Ok("edited".into()))), Ok("edited".into()));
    assert_eq!(turn_claimed_ledger::<String, u8>(Effective(Err(3))), Err(Conflict));
}

#[test]
fn deferred_write_keeps_original_failure_clock_and_dispatch() {
    use DeferredAction::*;
    use DeferredWritePlan::{Append, ReadAttempt, ReadFailure, Record};
    let codes = DeferredRefusals { revoked: 1, expired: 2, agent: 3, authority: 4 };
    for (action, code) in [(Revoked, 1), (Expired, 2), (AgentUnavailable, 3), (AuthorityUnavailable, 4)] {
        assert_eq!(turn_deferred_write::<_, u64>(DeferredWrite::Decision { action, codes, now: "now" }),
            Record { code, at: "now" });
    }
    assert_eq!(turn_deferred_write::<_, usize>(DeferredWrite::Decision {
        action: Requeue(4), codes, now: "now",
    }), ReadAttempt(4));
    assert_eq!(turn_deferred_write::<u8, _>(DeferredWrite::Taken(Some(17u64))), ReadFailure(17));
    assert_eq!(turn_deferred_write::<u8, u64>(DeferredWrite::Taken(None)), DeferredWritePlan::Corrupt);

    let attempt = |failure| turn_deferred_write::<u8, _>(DeferredWrite::Attempt {
        dispatch: 17u64, failure, original_time: "old failure", fingerprint: "original fingerprint",
        cursor: 9, delay: 4,
    });
    assert_eq!(attempt(Some(10)), Append {
        dispatch: 17, at: "old failure", fingerprint: "original fingerprint", cursor: 9, retry_at: 14,
    });
    assert_eq!(attempt(None), DeferredWritePlan::Corrupt);
    assert_eq!(attempt(Some(u64::MAX)), DeferredWritePlan::Corrupt);
}

#[test]
fn retained_credit_preserves_decoded_value_and_original_binding_refusal() {
    use RetainedCreditRead::*;
    use RetainedCreditRefusal::*;

    assert_eq!(turn_retained_credit::<u64, u8>(Decode(Ok(7))), Ok(7));
    assert_eq!(turn_retained_credit::<u64, u8>(Decode(Err(1))), Err(Corrupt));
    assert_eq!(turn_retained_credit::<u64, u8>(RequireBinding(Ok(Some(13)))), Ok(13));
    assert_eq!(turn_retained_credit::<u64, u8>(RequireBinding(Ok(None))), Err(Corrupt));
    assert_eq!(turn_retained_credit::<u64, u8>(RequireBinding(Err(17))), Err(Binding(17)));
    assert_eq!(turn_retained_credit::<u64, u8>(Identity { matches: true, value: 19 }), Ok(19));
    assert_eq!(turn_retained_credit::<u64, u8>(Identity { matches: false, value: 19 }), Err(Corrupt));
}

#[test]
fn verified_evidence_keeps_the_original_fold_and_refusal() {
    use EvidenceCustodyPlan::*;
    use FinishStatus::*;
    use InterruptObservation::*;

    let prefix = |choice| turn_evidence_custody::<_, u8>(EvidenceCustody::Prefix { original: "fold", choice });
    assert_eq!(prefix(VerificationStep::Start(11)), Prefix { original: "fold", cursor: 11 });
    assert_eq!(prefix(VerificationStep::Invalid), Invalid);
    assert_eq!(prefix(VerificationStep::Corrupt), Corrupt);
    assert_eq!(turn_evidence_custody::<_, u8>(EvidenceCustody::Status {
        original: "stored status", choice: VerificationStep::Verified,
    }), Verified("stored status"));
    assert_eq!(turn_evidence_custody::<_, u8>(EvidenceCustody::Qualified {
        source: "terminal row", allowed: false,
    }), None);
    let end = |kind, observed| turn_evidence_custody::<_, u8>(EvidenceCustody::End {
        source: "terminal row", observed, kind,
    });
    assert_eq!(end(MissedWrite, Ok(Completed)), Verified("terminal row"));
    assert_eq!(end(EndedDispatch, Ok(InProgress)), Verified("terminal row"));
    assert_eq!(end(MissedWrite, Ok(InProgress)), None);
    assert_eq!(end(EndedDispatch, Ok(Completed)), None);
    assert_eq!(end(MissedWrite, Err(3)), Refused(3));
    assert_eq!(end(EndedDispatch, Err(5)), Refused(5));
    let pending = |choice| turn_evidence_custody::<_, u8>(EvidenceCustody::Pending { fold: "fold", choice });
    assert_eq!(pending(Ok(VerificationStep::Retain)), Retain);
    assert_eq!(pending(Ok(VerificationStep::Apply)), Apply("fold"));
    assert_eq!(pending(Err(9)), Refused(9));
}

#[test]
fn only_an_actual_pending_skill_blocks_conversation() {
    use TurnSkillState::*;
    assert!(!turn_pending_skill(&[]));
    assert!(!turn_pending_skill(&[Installed, Failed]));
    assert!(turn_pending_skill(&[Pending]));
    assert!(turn_pending_skill(&[Installed, Failed, Pending]));
    assert!(turn_pending_skill(&[Pending, Installed, Failed]));
}

#[test]
fn canonical_content_keeps_original_bounds_and_adjacency() {
    use ContentAction::*;
    let state = ContentState { bytes: 7, meaningful: false, external: false };
    assert_eq!(turn_canonical_content(ContentCheck::Count(0)), InvalidCount);
    assert_eq!(turn_canonical_content(ContentCheck::Count(32)), Read);
    assert_eq!(turn_canonical_content(ContentCheck::Count(33)), InvalidCount);
    for (length, adjacent, expected) in [
        (3, true, Merge(ContentState { bytes: 10, meaningful: true, external: false })),
        (3, false, Append(ContentState { bytes: 10, meaningful: true, external: false })),
        (4, false, TooLarge),
        (usize::MAX, true, TooLarge),
    ] {
        assert_eq!(turn_canonical_content(ContentCheck::Text {
            state, text_bytes: length, meaningful: Some(true), follows_text: adjacent, limit: 10,
        }), expected);
    }
    assert_eq!(turn_canonical_content(ContentCheck::Text {
        state, text_bytes: 3, meaningful: None, follows_text: false, limit: 10,
    }), ReadText);
    assert_eq!(turn_canonical_content(ContentCheck::Text {
        state, text_bytes: 4, meaningful: None, follows_text: false, limit: 10,
    }), TooLarge);
    assert_eq!(turn_canonical_content(ContentCheck::Event(state)), Read);
    let with_event = ContentState { bytes: 11, meaningful: false, external: true };
    assert_eq!(turn_canonical_content(ContentCheck::EventBytes { state, reference_bytes: 4 }), Append(with_event));
    assert_eq!(turn_canonical_content(ContentCheck::Event(with_event)), RepeatedEvent);
    assert_eq!(turn_canonical_content(ContentCheck::Attachment {
        state, id_ok: true, media_ok: true, has_slash: true, fingerprint: &[b'a'; 64], size: 1,
    }), Append(ContentState { meaningful: true, ..state }));
    assert_eq!(turn_canonical_content(ContentCheck::Attachment {
        state, id_ok: true, media_ok: true, has_slash: false, fingerprint: &[b'a'; 64], size: 1,
    }), InvalidAttachment);
    assert_eq!(turn_canonical_content(ContentCheck::Finish { state: with_event, task: true, limit: 10 }), TooLarge);
    assert_eq!(turn_canonical_content(ContentCheck::Finish { state: with_event, task: true, limit: 11 }), Empty);
    let meaningful_event = ContentState { meaningful: true, ..with_event };
    assert_eq!(turn_canonical_content(ContentCheck::Finish { state: meaningful_event, task: true, limit: 11 }), EventTask);
    assert_eq!(turn_canonical_content(ContentCheck::Finish { state: meaningful_event, task: false, limit: 11 }), ValidateTask);
}
