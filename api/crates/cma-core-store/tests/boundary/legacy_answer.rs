use super::mongo_peer::Peer;
use cma_core_store::{legacy_answer::rules::*, CoreStore};
use mongodb::bson::{doc, Document};

#[test]
fn read_requires_the_original_custody_and_at_least_the_captured_head() {
    let captured = AnswerScope {
        incarnation: "incarnation",
        owner: "account-a",
        worktree: "worktree",
        workspace: "workspace",
        sandbox: "sandbox",
        head: 12,
    };
    assert!(answer_scope_matches(captured, captured));
    assert!(answer_scope_matches(
        captured,
        AnswerScope {
            head: 13,
            ..captured
        }
    ));
    for drift in [
        AnswerScope {
            owner: "account-b",
            head: 13,
            ..captured
        },
        AnswerScope {
            incarnation: "replacement",
            ..captured
        },
        AnswerScope {
            worktree: "other",
            ..captured
        },
        AnswerScope {
            workspace: "other",
            ..captured
        },
        AnswerScope {
            sandbox: "other",
            ..captured
        },
        AnswerScope {
            head: 11,
            ..captured
        },
    ] {
        assert!(!answer_scope_matches(captured, drift));
    }
}

#[test]
fn answers_begin_at_row_two_and_end_before_head() {
    assert!(!answer_in_window(-1, 8));
    assert!(!answer_in_window(1, 8));
    assert!(answer_in_window(2, 8));
    assert!(answer_in_window(7, 8));
    assert!(!answer_in_window(8, 8));
    assert!(!answer_in_window(2, 2));
    assert!(answer_in_window(
        i128::from(u64::MAX) - 1,
        i128::from(u64::MAX)
    ));
}

#[test]
fn witness_uses_positive_sequence_and_exact_hex_grammar() {
    let good = [b'F'; 64];
    assert!(valid_witness(WitnessFacts {
        sequence: 1,
        digest: &good
    }));
    assert!(!valid_witness(WitnessFacts {
        sequence: 0,
        digest: &good
    }));
    let bad = [b'g'; 64];
    assert!(!valid_witness(WitnessFacts {
        sequence: 1,
        digest: &bad
    }));
    assert!(!valid_witness(WitnessFacts {
        sequence: 1,
        digest: &good[..63]
    }));
}

#[test]
fn witness_replay_is_case_sensitive_and_requires_the_same_row() {
    let stored = WitnessFacts {
        sequence: 1,
        digest: &[b'A'; 64],
    };
    assert!(witness_matches(stored, stored));
    assert!(!witness_matches(
        stored,
        WitnessFacts {
            sequence: 2,
            ..stored
        }
    ));
    assert!(!witness_matches(
        stored,
        WitnessFacts {
            digest: &[b'a'; 64],
            ..stored
        }
    ));
    assert!(!witness_matches(
        stored,
        WitnessFacts {
            digest: &[b'A'; 63],
            ..stored
        }
    ));
}

#[test]
fn retained_proof_requires_exact_identity_and_legal_phase() {
    let digest = [b'A'; 64];
    let answer = WitnessFacts {
        sequence: 3,
        digest: &digest,
    };
    let start = WitnessFacts {
        sequence: 1,
        digest: &digest,
    };
    let end = WitnessFacts {
        sequence: 5,
        digest: &digest,
    };
    let check = |stored_owner, phase| {
        retained_proof_matches(
            ProofFacts {
                key: "key",
                owner: stored_owner,
                answer,
                phase,
            },
            "key",
            "owner-a",
            3,
            5,
        )
    };
    assert!(!check("owner-b", PhaseFacts::Prefix { before: 3 }));
    assert!(check("owner-a", PhaseFacts::Prefix { before: 2 }));
    assert!(!check("owner-a", PhaseFacts::Prefix { before: 1 }));
    assert!(check("owner-a", PhaseFacts::Suffix { start, after: 5 }));
    assert!(!check("owner-a", PhaseFacts::Suffix { start, after: 6 }));
    assert!(check("owner-a", PhaseFacts::Ready { start, end }));
    assert!(!check("owner-a", PhaseFacts::Ready { start, end: answer }));
}

#[test]
fn page_charges_raw_bytes_and_allows_only_one_oversized_first_row() {
    let cap = 4 * 1024 * 1024;
    assert_eq!(charge_page_row(0, cap + 1), Some(cap + 1));
    assert_eq!(charge_page_row(cap + 1, 1), None);
    assert_eq!(charge_page_row(1, cap), None);
    assert_eq!(charge_page_row(1, cap - 1), Some(cap));
    assert_eq!(charge_page_row(1, usize::MAX), None);
}

#[test]
fn scan_plans_pin_direction_start_witness_and_bounds() {
    assert_eq!(
        scan_plan(ScanPosition::<u64>::Prefix(8), 9),
        ScanPlan::Prefix {
            before: 8,
            expected: 7
        }
    );
    assert_eq!(
        scan_plan(
            ScanPosition::Suffix {
                start: 17,
                after: 8
            },
            9
        ),
        ScanPlan::Suffix {
            start: 17,
            after: 8,
            through: 9,
            expected: 9
        }
    );
    assert_eq!(
        scan_plan(
            ScanPosition::Suffix {
                start: 17,
                after: 8
            },
            8
        ),
        ScanPlan::Refuse
    );
    assert_eq!(scan_plan(ScanPosition::<u64>::Ready, 9), ScanPlan::Refuse);
}

#[test]
fn scan_only_reads_positive_rows_through_the_head() {
    assert!(!scan_row_in_range(0, 8));
    assert!(!scan_row_in_range(9, 8));
    assert!(scan_row_in_range(1, 8));
    assert!(scan_row_in_range(8, 8));
}

#[test]
fn scan_step_refuses_past_the_ascending_head() {
    assert_eq!(scan_advance(8, 8, ScanDirection::Ascending), None);
    assert_eq!(scan_advance(8, 8, ScanDirection::Descending), Some(7));
    assert_eq!(scan_advance(1, 8, ScanDirection::Descending), Some(0));
    assert_eq!(scan_advance(0, 8, ScanDirection::Descending), None);
    assert_eq!(
        scan_advance(i64::MAX - 1, i64::MAX, ScanDirection::Ascending),
        Some(i64::MAX)
    );
    assert_eq!(
        scan_advance(i64::MAX, i64::MAX, ScanDirection::Ascending),
        None
    );
}

#[test]
fn preparation_write_fences_the_exact_unquarantined_legacy_aggregate() {
    let guard = preparation_guard("agent-a", 6, 14);
    assert_eq!(guard.agent, "agent-a");
    assert_eq!((guard.revision, guard.head), (6, 14));
    assert_eq!(guard.schema, 1_i64);
    assert!(!guard.quarantine_exists);
}

#[test]
fn preparation_write_requires_exactly_one_match() {
    assert!(!preparation_matched(0));
    assert!(preparation_matched(1));
    assert!(!preparation_matched(2));
}

#[test]
fn point_query_pins_the_requested_agent_sequence_and_index() {
    let point = point_query("agent-a", 7, true);
    assert_eq!((point.agent_field, point.agent), ("agent_id", "agent-a"));
    assert_eq!((point.sequence_field, point.sequence), ("seq", 7));
    assert_eq!(point.hint, "agent_log_sequence");
    assert!(point.snapshot);
    assert!(!point_query("agent-a", 7, false).snapshot);
}

#[test]
fn point_lineage_refuses_another_agent_or_row() {
    assert!(point_lineage("agent-a", 7, "agent-a", 7));
    assert!(!point_lineage("agent-a", 7, "agent-a", 8));
    assert!(!point_lineage("agent-a", 7, "agent-b", 7));
    assert!(point_evidence("agent-a", 7, "agent-a", 7, Some(0)));
    assert!(!point_evidence("agent-a", 7, "agent-a", 7, None));
    assert!(!point_evidence("agent-a", 7, "agent-b", 7, Some(0)));
    assert!(!point_evidence("agent-a", 7, "agent-a", 8, Some(0)));
}

#[test]
fn signed_coordinates_have_an_inclusive_mongodb_limit() {
    assert_eq!(signed_coordinate(0), Some(0));
    assert_eq!(signed_coordinate(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(signed_coordinate(i64::MAX as u64 + 1), None);
    assert_eq!(signed_coordinate(u64::MAX), None);
}

#[test]
fn ready_receipt_cannot_cross_the_captured_head() {
    assert!(!ready_bound(8, 7));
    assert!(ready_bound(8, 8));
    assert!(ready_bound(8, 9));
}

#[test]
fn preparation_status_distinguishes_saved_incomplete_and_ready_proofs() {
    assert_eq!(preparation_status(false), "preparing");
    assert_eq!(preparation_status(true), "ready");
}

#[test]
fn dispatch_reuses_only_the_ready_endpoints_in_order() {
    let retained = Phase::Ready {
        start: "7",
        end: "11",
    };
    assert_eq!(
        preparation_dispatch(&retained),
        (Some((&"7", &"11")), "ready")
    );

    let unfinished_suffix = Phase::Suffix {
        start: "7",
        after: 10,
    };
    assert_eq!(
        preparation_dispatch(&unfinished_suffix),
        (None, "preparing")
    );
    let unfinished_prefix = Phase::<&str>::Prefix { before: 8 };
    assert_eq!(
        preparation_dispatch(&unfinished_prefix),
        (None, "preparing")
    );
}

#[test]
fn scan_query_keeps_bson_operator_order_and_witness() {
    let prefix = Phase::Prefix { before: 9 };
    let query = scan_query(&prefix, 15).unwrap();
    assert_eq!((query.first_field, query.first_bound), ("$lt", 9));
    assert_eq!((query.second_field, query.second_bound), ("$gt", 0));
    assert_eq!((query.order, query.expected), (-1, 8));
    assert_eq!(query.direction, ScanDirection::Descending);
    assert!(query.verify_start.is_none());
    assert!(scan_query(&Phase::Prefix { before: 1 }, 15).is_none());

    let suffix = Phase::Suffix {
        start: Witness {
            seq: 7,
            digest: "fixture".into(),
        },
        after: 10,
    };
    let query = scan_query(&suffix, 12).unwrap();
    assert_eq!((query.first_field, query.first_bound), ("$gt", 10));
    assert_eq!((query.second_field, query.second_bound), ("$lte", 12));
    assert_eq!((query.order, query.expected), (1, 11));
    assert_eq!(query.direction, ScanDirection::Ascending);
    let start = query.verify_start.unwrap();
    assert_eq!((start.seq, start.digest.as_str()), (7, "fixture"));
    assert!(scan_query(&suffix, 10).is_none());
}

#[test]
fn scan_transition_retains_the_answer_and_start_witness() {
    let start = Witness {
        seq: 7,
        digest: "fixture-start".to_owned(),
    };
    assert!(matches!(
        scan_transition(
            Phase::Prefix { before: 11 },
            8,
            8,
            AnswerEvent::TurnStarted(8),
            11
        ),
        PhaseStep::ReadStart { after: 11 }
    ));
    assert!(matches!(
        scan_transition(
            Phase::Prefix { before: 11 },
            8,
            8,
            AnswerEvent::TurnStarted(7),
            11
        ),
        PhaseStep::Refuse
    ));
    assert!(matches!(
        scan_transition(Phase::Suffix { start: start.clone(), after: 11 }, 12, 12, AnswerEvent::TurnCompleted(7), 11),
        PhaseStep::ReadEnd { start: Witness { seq: 7, digest } } if digest == "fixture-start"
    ));
    assert!(matches!(
        scan_transition(Phase::Suffix { start: start.clone(), after: 11 }, 12, 12, AnswerEvent::Other, 11),
        PhaseStep::Continue(Phase::Suffix { start: Witness { seq: 7, digest }, after: 12 }) if digest == "fixture-start"
    ));
    assert!(matches!(
        scan_transition(
            Phase::Suffix {
                start: start.clone(),
                after: 11
            },
            12,
            12,
            AnswerEvent::TurnCompleted(8),
            11
        ),
        PhaseStep::Refuse
    ));
    assert!(matches!(
        scan_transition(
            Phase::Ready {
                start: start.clone(),
                end: start
            },
            12,
            12,
            AnswerEvent::Other,
            11
        ),
        PhaseStep::Corrupt
    ));
}

#[test]
fn scan_preserves_exact_turn_endpoints_and_boundary_precedence() {
    assert_eq!(
        scan_action(AnswerScan::Prefix, 7, AnswerEvent::TurnStarted(6)),
        ScanAction::Refuse
    );
    assert_eq!(
        scan_action(AnswerScan::Prefix, 7, AnswerEvent::TurnStarted(7)),
        ScanAction::FoundStart
    );
    assert_eq!(
        scan_action(AnswerScan::Prefix, 7, AnswerEvent::Message),
        ScanAction::Continue
    );
    let suffix = AnswerScan::Suffix { turn: 7 };
    assert_eq!(
        scan_action(suffix, 9, AnswerEvent::TurnCompleted(7)),
        ScanAction::FoundEnd
    );
    for event in [
        AnswerEvent::TurnCompleted(8),
        AnswerEvent::Message,
        AnswerEvent::Boundary,
    ] {
        assert_eq!(scan_action(suffix, 9, event), ScanAction::Refuse);
    }
    assert_eq!(
        scan_action(suffix, 9, AnswerEvent::Other),
        ScanAction::Continue
    );
    assert_eq!(
        scan_action(AnswerScan::Ready, 9, AnswerEvent::Other),
        ScanAction::Corrupt
    );
}

#[test]
fn ready_receipt_requires_both_exact_turn_declarations() {
    assert!(endpoints_match(
        7,
        AnswerEvent::TurnStarted(7),
        AnswerEvent::TurnCompleted(7)
    ));
    assert!(!endpoints_match(
        7,
        AnswerEvent::TurnStarted(7),
        AnswerEvent::TurnCompleted(8)
    ));
    assert!(!endpoints_match(
        7,
        AnswerEvent::TurnStarted(6),
        AnswerEvent::TurnCompleted(7)
    ));
}

#[test]
fn answer_content_preserves_original_nonblank_unicode() {
    assert_eq!(nonblank_message(None), None);
    assert_eq!(nonblank_message(Some("\u{2003}\t")), None);
    assert_eq!(nonblank_message(Some("  café\n")), Some("  café\n"));
}

#[test]
fn aggregate_quarantine_precedes_format_and_preserves_the_original_row() {
    assert_eq!(current_row::<u64>(None), CurrentRow::Missing);
    assert_eq!(current_row(Some((17u64, true))), CurrentRow::Quarantined);
    assert_eq!(
        current_row(Some((17u64, false))),
        CurrentRow::CheckFormat(17)
    );
}

#[test]
fn only_the_confirmed_legacy_format_allows_agent_decode() {
    assert_eq!(current_format::<u64, u8>(Ok(None)), CurrentFormat::Decode);
    assert_eq!(
        current_format::<u64, u8>(Ok(Some(17))),
        CurrentFormat::Advanced
    );
    assert_eq!(current_format::<u64, u8>(Err(9)), CurrentFormat::Invalid(9));
}

#[test]
fn receipt_reads_start_answer_then_terminal_on_one_session() {
    use std::future::{ready, Future};
    use std::task::{Context, Poll, Waker};

    for refusal in [None, Some(4), Some(17), Some(34)] {
        let mut original = Vec::new();
        let mut trace = Vec::new();
        let expected = match refusal {
            None | Some(34) => &[4, 17, 34][..],
            Some(17) => &[4, 17],
            Some(4) => &[4],
            _ => unreachable!(),
        };
        {
            let mut read = std::pin::pin!(read_receipt_points(
                &mut original,
                4,
                17,
                34,
                |session, coordinate| {
                    session.push(coordinate);
                    trace.push(coordinate);
                    ready(if refusal == Some(coordinate) {
                        Err(coordinate)
                    } else {
                        Ok((session, coordinate))
                    })
                },
            ));
            let result = read.as_mut().poll(&mut Context::from_waker(Waker::noop()));
            match result {
                Poll::Ready(Ok((session, rows))) => {
                    assert_eq!(refusal, None);
                    assert_eq!(rows, [4, 17, 34]);
                    assert_eq!(session.as_slice(), expected);
                }
                Poll::Ready(Err(coordinate)) => assert_eq!(refusal, Some(coordinate)),
                Poll::Pending => panic!("the point reader completes synchronously"),
            }
        }
        assert_eq!(trace.as_slice(), expected);
        assert_eq!(original.as_slice(), expected);
    }
}

#[test]
fn erasure_gate_preserves_the_driver_error_and_refuses_unknown_authority() {
    assert_eq!(account_gate::<i64>(Ok(false)), AccountReadiness::Proceed);
    assert_eq!(account_gate::<i64>(Ok(true)), AccountReadiness::Erasing);
    assert_eq!(account_gate(Err(17)), AccountReadiness::Unavailable(17));
}

#[test]
fn proof_key_keeps_original_incarnation_and_signed_sequence() {
    use cma_core_store::legacy_answer::key_from_incarnation;

    assert_eq!(key_from_incarnation("original", 41), "original:41");
    assert_eq!(key_from_incarnation("tenant:agent", -1), "tenant:agent:-1");
    assert_eq!(
        key_from_incarnation("original", i64::MAX),
        "original:9223372036854775807"
    );
}

#[tokio::test]
async fn proof_rows_are_read_only_after_their_migration() {
    let status = doc! {"ok": 1, "authInfo": {"authenticatedUserPrivileges": []}};
    let refused = doc! {"ok": 0, "code": 13_i32, "errmsg": "refused"};
    let peer = Peer::start([]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let unasked = |_: &Document, _: &str, _: &Document| panic!("nobody asks for the rights");
    assert_eq!(
        store.require_proof_reads(false, unasked).await,
        Err("legacy answer reads require their completed schema migration")
    );
    assert!(peer.commands().is_empty());

    peer.plan([refused]);
    assert_eq!(
        store.require_proof_reads(true, unasked).await,
        Err("legacy answer proof read authority unavailable")
    );
    peer.commands();

    for (granted, expected) in [
        (true, Ok(())),
        (
            false,
            Err("legacy answer proof read authority insufficient"),
        ),
    ] {
        peer.plan([status.clone()]);
        let check = |answer: &Document, database: &str, required: &Document| {
            assert_eq!(answer.get("authInfo"), status.get("authInfo"));
            assert_eq!(database, "peer");
            let rows = doc! {"db": "peer", "collection": "agent_legacy_answer_proofs_v1"};
            let rights = doc! {"resource": rows, "actions": ["find", "listIndexes", "remove"]};
            assert_eq!(required, &doc! {"privileges": [rights]});
            granted
        };
        assert_eq!(store.require_proof_reads(true, check).await, expected);
        let commands = peer.commands();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].get_i32("connectionStatus").unwrap(), 1);
        assert!(commands[0].get_bool("showPrivileges").unwrap());
    }
}
