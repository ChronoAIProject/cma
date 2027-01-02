use cma_core_store::stale_turns::{rules::CheckEnd, terminal_rules::*};

#[test]
fn only_deadlines_cut_short() {
    for end in [CheckEnd::Settled, CheckEnd::Open, CheckEnd::OutOfTime] {
        assert_eq!(check_end(Ok(end)), CheckAction::Clear(end));
    }
    for (reason, end) in [
        ("observation_timeout", CheckEnd::OutOfTime),
        ("terminal_investigation_timeout", CheckEnd::OutOfTime),
        ("output_uncommitted", CheckEnd::Open),
        ("observation_timeout_extra", CheckEnd::Open),
    ] {
        assert_eq!(check_end(Err(reason)), CheckAction::Report { reason, end });
    }
}

#[test]
fn an_early_question_keeps_its_restriction() {
    for (mode, observed_prewrite, for_terminal, prewrite_only) in [
        (CheckMode::Observe, false, false, false),
        (CheckMode::Observe, true, false, true),
        (CheckMode::Ask, false, true, true),
        (CheckMode::Ask, true, true, true),
        (CheckMode::Stop, false, true, false),
        (CheckMode::Stop, true, true, true),
    ] {
        assert_eq!(
            investigation_plan(mode, observed_prewrite),
            InvestigationPlan {
                for_terminal,
                prewrite_only,
            },
        );
    }
}

#[test]
fn an_early_hold_keeps_no_check() {
    assert_eq!(
        select_check(CheckMode::Ask, None),
        (Some(CheckMode::Ask), None)
    );
    assert_eq!(
        select_check(CheckMode::Ask, Some("tool_active")),
        (None, Some("tool_active"))
    );
}

#[test]
fn refresh_preserves_the_correct_hold() {
    for (purpose, hold, progress) in [
        (ObservationUse::Investigate, "tool_active", None),
        (
            ObservationUse::ConfirmStop,
            "identity_changed",
            Some("identity_changed"),
        ),
        (
            ObservationUse::ConfirmSettlement,
            "tool_active",
            Some("progressing"),
        ),
    ] {
        let held = observation_action::<u64>(purpose, TurnObservation::Hold("tool_active"));
        let progressing = observation_action::<u64>(purpose, TurnObservation::Progressing);
        let quiet = observation_action(purpose, TurnObservation::Quiet(42u64));
        assert!(matches!(held, ObservationAction::Hold(reason) if reason == hold));
        assert!(match progress {
            Some(expected) =>
                matches!(progressing, ObservationAction::Hold(reason) if reason == expected),
            None => matches!(progressing, ObservationAction::Open),
        });
        assert!(matches!(quiet, ObservationAction::Continue(42u64)));
    }
}

#[test]
fn decline_needs_a_present_empty_assembly() {
    assert_eq!(
        decline_action(DeclineCheck::Stream {
            stop_requested: false,
            has_stream: true,
        }),
        DeclineAction::ReadClock,
    );
    for (stop_requested, has_stream) in [(true, true), (false, false)] {
        assert_eq!(
            decline_action(DeclineCheck::Stream {
                stop_requested,
                has_stream
            }),
            DeclineAction::Skip,
        );
    }
    for (may_ask_now, empty, expected) in [
        (true, Some(true), DeclineAction::Ask),
        (true, None, DeclineAction::Skip),
        (true, Some(false), DeclineAction::Skip),
        (false, Some(true), DeclineAction::Skip),
    ] {
        assert_eq!(
            decline_action(DeclineCheck::Assembly { may_ask_now, empty }),
            expected
        );
    }
}

#[test]
fn only_the_permitted_terminal_action_follows() {
    use ProducerRefusal::{CanonicalResult, Unconfirmed, Unsupported};

    for prewrite_only in [true, false] {
        assert!(matches!(
            terminal_action(TerminalAnswer::Decline {
                prewrite_only,
                answer: Some(Ok(7u32))
            }),
            TerminalAction::UseProof {
                kind: ProofKind::Unwritten,
                value: 7
            },
        ));
        for (answer, hold) in [
            (Some(Err(CanonicalResult)), Some("canonical_result")),
            (
                Some(Err(Unsupported)),
                prewrite_only.then_some("producer_seal_unavailable"),
            ),
            (
                Some(Err(Unconfirmed)),
                prewrite_only.then_some("producer_seal_unconfirmed"),
            ),
            (None, prewrite_only.then_some("producer_seal_unconfirmed")),
        ] {
            let action = terminal_action::<u32>(TerminalAnswer::Decline {
                prewrite_only,
                answer,
            });
            assert!(match hold {
                Some(expected) =>
                    matches!(action, TerminalAction::Hold(reason) if reason == expected),
                None => matches!(action, TerminalAction::ReadSeal),
            });
        }
    }
    for empty in [None, Some(true), Some(false)] {
        assert!(matches!(
            terminal_action(TerminalAnswer::Seal {
                answer: Ok(11u32),
                empty
            }),
            TerminalAction::UseProof {
                kind: ProofKind::Stopped,
                value: 11
            },
        ));
        for (error, hold) in [
            (Unsupported, Some("producer_seal_unavailable")),
            (CanonicalResult, Some("canonical_result")),
            (
                Unconfirmed,
                (empty == Some(false)).then_some("output_uncommitted"),
            ),
        ] {
            let action = terminal_action::<u32>(TerminalAnswer::Seal {
                answer: Err(error),
                empty,
            });
            assert!(match hold {
                Some(expected) =>
                    matches!(action, TerminalAction::Hold(reason) if reason == expected),
                None => matches!(action, TerminalAction::RefreshForStop),
            });
        }
    }
    for (result, expected) in [
        (Ok(()), "producer_stop_pending"),
        (Err(CanonicalResult), "canonical_result"),
        (Err(Unsupported), "producer_seal_unconfirmed"),
        (Err(Unconfirmed), "producer_seal_unconfirmed"),
    ] {
        assert!(matches!(
            terminal_action::<u32>(TerminalAnswer::Stop(result)),
            TerminalAction::Hold(reason) if reason == expected,
        ));
    }
}

#[test]
fn proof_counts_both_sizes_and_the_exact_key() {
    for (kind, matches_unwritten, matches_admitted_stop, our_stop_key, valid) in [
        (ProofKind::Unwritten, true, false, true, true),
        (ProofKind::Unwritten, true, false, false, false),
        (ProofKind::Unwritten, false, true, true, false),
        (ProofKind::Stopped, true, false, true, false),
        (ProofKind::Stopped, false, true, false, true),
    ] {
        assert_eq!(
            proof_valid(ProofCheck::Identity {
                kind,
                matches_unwritten,
                matches_admitted_stop,
                our_stop_key
            }),
            valid,
        );
    }
    for (bytes_read, encoded_bytes, valid) in
        [(4096, 4096, true), (4097, 4096, false), (4096, 4097, false)]
    {
        assert_eq!(
            proof_valid(ProofCheck::Size {
                bytes_read,
                encoded_bytes,
                limit: 4096
            }),
            valid
        );
    }
}

#[test]
fn a_changed_turn_or_lost_recorder_refuses_the_effect() {
    for (fence, expected) in [
        (
            TurnFence::Targets {
                same_turn: true,
                same_receipt: true,
            },
            Ok(()),
        ),
        (
            TurnFence::Targets {
                same_turn: false,
                same_receipt: true,
            },
            Err("identity_changed"),
        ),
        (
            TurnFence::Targets {
                same_turn: true,
                same_receipt: false,
            },
            Err("identity_changed"),
        ),
        (TurnFence::SettlementTarget(false), Err("identity_changed")),
        (TurnFence::SettlementTarget(true), Ok(())),
        (TurnFence::StopKey(false), Err("identity_changed")),
        (TurnFence::StopKey(true), Ok(())),
        (TurnFence::Recorder(false), Err("recorder_unavailable")),
        (TurnFence::Recorder(true), Ok(())),
    ] {
        assert_eq!(terminal_fence(fence), expected);
    }
}

#[test]
fn conflict_is_distinct_from_an_unconfirmed_write() {
    assert_eq!(settlement_hold(true), "terminal_conflict");
    assert_eq!(settlement_hold(false), "terminal_unconfirmed");
}
