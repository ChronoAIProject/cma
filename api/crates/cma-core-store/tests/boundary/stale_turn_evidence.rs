use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_core_store::stale_turns::evidence::rules::*;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[test]
fn evidence_rules_keep_every_probe_hold_and_wait() {
    for (bytes, usable) in [(0, false), (1, true), (256, true), (257, false)] {
        assert_eq!(key_is_usable(bytes), usable);
    }

    let row = ProbeRow {
        id: "control",
        kind: "message",
        age: 0,
        delivery: None,
        status: Some("in_progress"),
        turn: 21,
        cancelled_turn: Some(21),
        target: Some("source"),
    };
    let deliveries = [
        None,
        Some("dispatch_fenced"),
        Some("write_confirmed"),
        Some("execution_observed"),
        Some("recovery_required"),
    ];
    for age in [0, 14, 15, 899, 900, u64::MAX] {
        for delivery in deliveries {
            let row = ProbeRow {
                age,
                delivery,
                ..row
            };
            let fenced = delivery == Some("dispatch_fenced");
            let unclear = delivery == Some("recovery_required");
            let response = age >= 900 || (age >= 15 && fenced) || unclear;
            assert_eq!(
                probe_selection(row),
                if response {
                    ProbeSelection::Response
                } else {
                    ProbeSelection::Ignore
                },
                "{row:?}"
            );
            let stop = ProbeRow {
                kind: "interrupt",
                ..row
            };
            let due = age >= 15 && (fenced || delivery == Some("write_confirmed"));
            assert_eq!(
                probe_selection(stop),
                if due {
                    ProbeSelection::Stop { response: "source" }
                } else {
                    ProbeSelection::Ignore
                },
                "{stop:?}"
            );
            for refused in [
                ProbeRow {
                    kind: "steer",
                    ..stop
                },
                ProbeRow {
                    status: Some("queued"),
                    ..stop
                },
                ProbeRow {
                    status: None,
                    ..stop
                },
                ProbeRow {
                    cancelled_turn: Some(20),
                    ..stop
                },
                ProbeRow {
                    cancelled_turn: None,
                    ..stop
                },
                ProbeRow {
                    target: Some("control"),
                    ..stop
                },
                ProbeRow {
                    target: None,
                    ..stop
                },
            ] {
                assert_eq!(
                    probe_selection(refused),
                    ProbeSelection::Ignore,
                    "{refused:?}"
                );
            }
        }
    }

    for can_ask in [false, true] {
        for send in [
            OpenSend::Fenced,
            OpenSend::Unclear,
            OpenSend::Received,
            OpenSend::Closed,
        ] {
            let probed = match send {
                OpenSend::Received => true,
                OpenSend::Fenced | OpenSend::Unclear => can_ask,
                OpenSend::Closed => false,
            };
            for status in [
                None,
                Some("queued"),
                Some("in_progress"),
                Some("waiting_action"),
            ] {
                let waiting = status == Some("waiting_action");
                let hold = if probed {
                    None
                } else {
                    Some(HoldReason::DeliveryUncertain)
                };
                let approval = waiting.then_some(HoldReason::ApprovalPending);
                assert_eq!(early_hold(status, send, can_ask), approval.or(hold));
            }
        }
    }

    let candidate = TurnIdentity {
        command: "source",
        agent: "agent",
        turn: 21,
        generation: 3,
    };
    for (status, open) in [
        (AgentResponseStatus::Queued, None),
        (AgentResponseStatus::InProgress, None),
        (
            AgentResponseStatus::WaitingAction,
            Some(HoldReason::ApprovalPending),
        ),
        (
            AgentResponseStatus::Completed,
            Some(HoldReason::CanonicalResult),
        ),
        (
            AgentResponseStatus::Failed,
            Some(HoldReason::CanonicalResult),
        ),
        (
            AgentResponseStatus::Cancelled,
            Some(HoldReason::CanonicalResult),
        ),
    ] {
        let response = ResponseEvidence {
            status,
            command: "source",
            agent: "agent",
            is_message: true,
            dispatch: Some(candidate),
        };
        assert_eq!(response_hold(candidate, response), open);
        let done = open == Some(HoldReason::CanonicalResult);
        let refusal = |reason| {
            Some(if done {
                HoldReason::CanonicalResult
            } else {
                reason
            })
        };
        assert_eq!(
            response_hold(
                candidate,
                ResponseEvidence {
                    dispatch: None,
                    ..response
                }
            ),
            refusal(HoldReason::DeliveryUncertain)
        );
        for changed in [
            ResponseEvidence {
                command: "other",
                ..response
            },
            ResponseEvidence {
                agent: "other",
                ..response
            },
            ResponseEvidence {
                is_message: false,
                ..response
            },
            ResponseEvidence {
                dispatch: Some(TurnIdentity {
                    command: "other",
                    ..candidate
                }),
                ..response
            },
            ResponseEvidence {
                dispatch: Some(TurnIdentity {
                    agent: "other",
                    ..candidate
                }),
                ..response
            },
            ResponseEvidence {
                dispatch: Some(TurnIdentity {
                    turn: 22,
                    ..candidate
                }),
                ..response
            },
            ResponseEvidence {
                dispatch: Some(TurnIdentity {
                    generation: 4,
                    ..candidate
                }),
                ..response
            },
        ] {
            assert_eq!(
                response_hold(candidate, changed),
                refusal(HoldReason::IdentityChanged),
                "{changed:?}"
            );
        }
    }

    let working = AgentEvidence {
        response: AgentResponseStatus::InProgress,
        delivery_allows_probe: true,
        active_turn: Some(21),
        generation: Some(3),
        owner_matches: true,
        status: AgentStatus::Working,
        operation_blocks: false,
    };
    assert_eq!(agent_hold(21, 3, working), None);
    for (changed, reason) in [
        // The first refusal wins when several apply.
        (
            AgentEvidence {
                response: AgentResponseStatus::Queued,
                active_turn: None,
                ..working
            },
            HoldReason::DeliveryUncertain,
        ),
        (
            AgentEvidence {
                delivery_allows_probe: false,
                status: AgentStatus::WaitingApproval,
                ..working
            },
            HoldReason::DeliveryUncertain,
        ),
        (
            AgentEvidence {
                active_turn: None,
                status: AgentStatus::WaitingApproval,
                ..working
            },
            HoldReason::IdentityChanged,
        ),
        (
            AgentEvidence {
                active_turn: Some(20),
                ..working
            },
            HoldReason::IdentityChanged,
        ),
        (
            AgentEvidence {
                generation: None,
                ..working
            },
            HoldReason::IdentityChanged,
        ),
        (
            AgentEvidence {
                generation: Some(4),
                ..working
            },
            HoldReason::IdentityChanged,
        ),
        (
            AgentEvidence {
                owner_matches: false,
                operation_blocks: true,
                ..working
            },
            HoldReason::IdentityChanged,
        ),
        (
            AgentEvidence {
                status: AgentStatus::WaitingApproval,
                operation_blocks: true,
                ..working
            },
            HoldReason::ApprovalPending,
        ),
        (
            AgentEvidence {
                status: AgentStatus::Ready,
                ..working
            },
            HoldReason::AgentControlPending,
        ),
        (
            AgentEvidence {
                status: AgentStatus::Stopping,
                ..working
            },
            HoldReason::AgentControlPending,
        ),
        (
            AgentEvidence {
                operation_blocks: true,
                ..working
            },
            HoldReason::AgentControlPending,
        ),
    ] {
        assert_eq!(agent_hold(21, 3, changed), Some(reason), "{changed:?}");
    }

    let parent = ParentEvidence {
        owner: "owner",
        agent_owner: "owner",
        status: SandboxStatus::Active,
        credential_pending: false,
        operation_in_flight: false,
        boot_known: true,
    };
    assert_eq!(parent_hold(parent), None);
    assert_eq!(
        parent_hold(ParentEvidence {
            boot_known: false,
            ..parent
        }),
        Some(HoldReason::RuntimeIdentityUnavailable)
    );
    for boot_known in [false, true] {
        for changed in [
            ParentEvidence {
                agent_owner: "other",
                boot_known,
                ..parent
            },
            ParentEvidence {
                status: SandboxStatus::Paused,
                boot_known,
                ..parent
            },
            ParentEvidence {
                credential_pending: true,
                boot_known,
                ..parent
            },
            ParentEvidence {
                operation_in_flight: true,
                boot_known,
                ..parent
            },
        ] {
            assert_eq!(
                parent_hold(changed),
                Some(HoldReason::ParentControlPending),
                "{changed:?}"
            );
        }
    }

    for flags in 0..32_u8 {
        let flag = |bit: u8| flags & (1 << bit) != 0;
        let (for_terminal, awaiting_input) = (flag(3), flag(4));
        let checkpoint = CheckpointEvidence {
            matches_agent: flag(0),
            assembling: flag(1),
            sealed: flag(2),
        };
        let open = checkpoint.assembling && (!for_terminal || !checkpoint.sealed);
        let hold = (!checkpoint.matches_agent || open).then_some(HoldReason::OutputUncommitted);
        assert_eq!(checkpoint_hold(Some(checkpoint), for_terminal), hold);
        assert_eq!(checkpoint_hold(None, for_terminal), None);
        let operations = [
            None,
            Some(OpenSend::Fenced),
            Some(OpenSend::Unclear),
            Some(OpenSend::Received),
            Some(OpenSend::Closed),
        ];
        for (age, operation) in [0, 14, 15, 899, 900]
            .into_iter()
            .flat_map(|age| operations.map(|operation| (age, operation)))
        {
            for stop_requested in [false, true] {
                for checkpoint in [None, Some(checkpoint)] {
                    let settled =
                        checkpoint.is_some_and(|retained| retained.sealed && !retained.assembling);
                    let waited = age >= 15 || operation == Some(OpenSend::Unclear);
                    let input = waited && for_terminal && awaiting_input && settled;
                    let expected = if age >= 900 || stop_requested {
                        TurnQuiet::Quiet {
                            prewrite_only: false,
                        }
                    } else if input {
                        TurnQuiet::Quiet {
                            prewrite_only: true,
                        }
                    } else {
                        TurnQuiet::Progressing
                    };
                    assert_eq!(
                        quiet_turn(
                            age,
                            stop_requested,
                            for_terminal,
                            awaiting_input,
                            operation,
                            checkpoint
                        ),
                        expected
                    );
                }
            }
        }
    }
    for (head, held) in [
        (9, true),
        (10, false),
        (137, false),
        (138, true),
        (u64::MAX, true),
    ] {
        assert_eq!(
            history_hold(10, head, 128),
            held.then_some(HoldReason::HistoryBudget)
        );
    }

    for (reason, name) in [
        (HoldReason::CanonicalResult, "canonical_result"),
        (HoldReason::DeliveryUncertain, "delivery_uncertain"),
        (HoldReason::IdentityChanged, "identity_changed"),
        (HoldReason::ApprovalPending, "approval_pending"),
        (HoldReason::AgentControlPending, "agent_control_pending"),
        (HoldReason::ParentControlPending, "parent_control_pending"),
        (
            HoldReason::RuntimeIdentityUnavailable,
            "runtime_identity_unavailable",
        ),
        (HoldReason::OutputUncommitted, "output_uncommitted"),
        (HoldReason::HistoryBudget, "history_budget"),
    ] {
        assert_eq!(hold_name(reason), name);
    }
}

#[test]
fn a_malformed_command_row_is_never_probed() {
    use cma_core_store::stale_turns::evidence::Candidate;
    use mongodb::bson::{doc, Bson, DateTime, Document};

    let now = DateTime::from_millis(1_767_225_600_000 + 900_000);
    let row = doc! {
        "_id": "source", "agent_id": "agent", "status": "in_progress",
        "record": {
            "receipt": {"envelope": {"command": {"type": "message"}}},
            "work": {"dispatch": {
                "fenced_at": "2026-01-01T00:00:00Z", "delivery": "write_confirmed",
                "turn_sequence": 21_i64, "runtime_generation": 3_i64,
            }},
        },
    };
    let selected = Candidate::from_row(&row, now).unwrap();
    assert_eq!(
        (selected.command.as_str(), selected.interrupt),
        ("source", None)
    );
    assert!(Candidate::from_row(&row, DateTime::from_millis(now.timestamp_millis() - 1)).is_none());
    assert!(Candidate::from_row(&row, DateTime::from_millis(-1)).is_none());

    fn dispatch(row: &mut Document) -> &mut Document {
        let record = row.get_document_mut("record").unwrap();
        let work = record.get_document_mut("work").unwrap();
        work.get_document_mut("dispatch").unwrap()
    }
    for field in ["fenced_at", "turn_sequence", "runtime_generation"] {
        for value in [
            None,
            Some(Bson::Null),
            Some(Bson::Int64(0)),
            Some(Bson::String("later".into())),
        ] {
            let mut changed = row.clone();
            match value {
                Some(value) => dispatch(&mut changed).insert(field, value),
                None => dispatch(&mut changed).remove(field),
            };
            assert!(Candidate::from_row(&changed, now).is_none(), "{field}");
        }
    }
    for field in ["_id", "agent_id"] {
        for (value, usable) in [
            (String::new(), false),
            ("k".repeat(256), true),
            ("k".repeat(257), false),
        ] {
            let mut changed = row.clone();
            changed.insert(field, value);
            assert_eq!(
                Candidate::from_row(&changed, now).is_some(),
                usable,
                "{field}"
            );
        }
    }

    assert_eq!(Candidate::early_hold(&row, false), None);
    let mut workless = row.clone();
    workless.get_document_mut("record").unwrap().remove("work");
    assert!(Candidate::from_row(&workless, now).is_none());
    for can_ask in [false, true] {
        assert_eq!(
            Candidate::early_hold(&workless, can_ask),
            Some("delivery_uncertain")
        );
    }
    workless.insert("status", "waiting_action");
    assert_eq!(
        Candidate::early_hold(&workless, false),
        Some("approval_pending")
    );
}

#[test]
fn a_stop_and_every_other_control_hold_the_turn() {
    use cma_core_store::stale_turns::evidence::other_controls;
    use layer2_core::ids::{AgentCommandId, AgentId};
    use mongodb::bson::{doc, Bson};

    assert_eq!(
        newest_delivery(Some("observed"), Some("sent")),
        Some("observed")
    );
    assert_eq!(newest_delivery(None, Some("sent")), Some("sent"));
    let hold = StopCheck::Hold;
    for (requested, sealed, row, next) in [
        (false, false, StopRow::Unread, StopCheck::Passed),
        (
            true,
            false,
            StopRow::Unread,
            hold(HoldReason::AgentControlPending),
        ),
        (true, true, StopRow::Unread, StopCheck::ReadControl),
        (
            true,
            true,
            StopRow::Missing,
            hold(HoldReason::IdentityChanged),
        ),
        (
            true,
            true,
            StopRow::Read {
                is_requested_stop: false,
            },
            hold(HoldReason::AgentControlPending),
        ),
        (
            true,
            true,
            StopRow::Read {
                is_requested_stop: true,
            },
            StopCheck::Passed,
        ),
    ] {
        assert_eq!(stop_check(requested, sealed, row), next);
    }
    assert_eq!(
        other_control_hold(true),
        Some(HoldReason::AgentControlPending)
    );
    assert_eq!(other_control_hold(false), None);

    let agent = AgentId("agt_a".into());
    let mut query = doc! {
        "agent_id": "agt_a",
        "status": {"$in": ["queued", "in_progress", "waiting_action"]},
        "record.receipt.envelope.command.type": {"$ne": "message"},
    };
    assert_eq!(other_controls(&agent, None, None), query);
    query.insert("_id", doc! {"$ne": "cmd_stop"});
    let stop = AgentCommandId("cmd_stop".into());
    assert_eq!(other_controls(&agent, Some(&stop), None), query);
    assert_eq!(other_controls(&agent, Some(&stop), Some(u64::MAX)), query);
    query.insert(
        "$nor",
        vec![doc! {
            "record.receipt.envelope.command.type": "interrupt",
            "record.target_turn": 21_i64,
            "record.work.dispatch": Bson::Null,
        }],
    );
    assert_eq!(other_controls(&agent, Some(&stop), Some(21)), query);

    for (for_terminal, not_received) in [(false, false), (false, true), (true, false)] {
        assert_eq!(unconfirmed_turn(for_terminal, not_received, Some(21)), None);
    }
    assert_eq!(unconfirmed_turn(true, true, Some(21)), Some(21));
    assert_eq!(unconfirmed_turn(true, true, None), None);
}

#[test]
fn every_send_state_keeps_its_name_and_answer() {
    use cma_core_store::stale_turns::evidence::{open_send, Candidate};
    use layer2_core::sandbox::store::open_send_rules::{awaits_proof, SendState};
    use mongodb::bson::doc;

    for (state, send) in [
        (SendState::Fenced, OpenSend::Fenced),
        (SendState::Unclear, OpenSend::Unclear),
        (SendState::Received, OpenSend::Received),
        (SendState::Closed, OpenSend::Closed),
    ] {
        assert_eq!(open_send(state), send);
        // Layer 2 and this rule agree on the sends that wait for a proof.
        let asked = early_hold(None, send, true).is_none();
        assert_eq!(asked, awaits_proof(state) || state == SendState::Received);
        let unasked = early_hold(None, send, false).is_none();
        assert_eq!(unasked, state == SendState::Received);
    }

    let row = |observation: Option<&str>| {
        let mut work = doc! {"dispatch": {"delivery": "dispatch_fenced"}};
        if let Some(delivery) = observation {
            work.insert("observation", doc! {"delivery": delivery});
        }
        doc! {"status": "in_progress", "record": {"work": work}}
    };
    for (observation, state) in [
        (None, SendState::Fenced),
        (Some("dispatch_fenced"), SendState::Fenced),
        (Some("recovery_required"), SendState::Unclear),
        (Some("write_confirmed"), SendState::Received),
        (Some("execution_observed"), SendState::Received),
        (Some("pre_write_failed"), SendState::Closed),
        (Some("runtime_lost"), SendState::Closed),
        (Some("unknown"), SendState::Closed),
    ] {
        assert_eq!(Candidate::send_state(&row(observation)), state);
    }
    assert_eq!(Candidate::send_state(&doc! {}), SendState::Closed);
}

mod develop_stale_turn_cases {
    use super::*;

    use cma_core_store::stale_turns::evidence::open_send;
        use layer2_core::sandbox::store::open_send_rules::SendState;

        const SENDS: [(SendState, OpenSend); 4] = [
        (SendState::Fenced, OpenSend::Fenced),
        (SendState::Unclear, OpenSend::Unclear),
        (SendState::Received, OpenSend::Received),
        (SendState::Closed, OpenSend::Closed),
    ];

    #[test]
    fn every_send_state_keeps_its_name() {
        for (state, send) in SENDS {
            assert_eq!(open_send(state), send);
        }
    }

    #[test]
    fn a_probe_holds_for_an_approval_or_an_open_send_without_a_question() {
        use HoldReason::{ApprovalPending, DeliveryUncertain};
        for (send, silent, asked) in [
            (OpenSend::Fenced, Some(DeliveryUncertain), None),
            (OpenSend::Unclear, Some(DeliveryUncertain), None),
            (OpenSend::Received, None, None),
            (
                OpenSend::Closed,
                Some(DeliveryUncertain),
                Some(DeliveryUncertain),
            ),
        ] {
            for (can_ask, hold) in [(false, silent), (true, asked)] {
                for status in [None, Some("in_progress"), Some("queued")] {
                    assert_eq!(early_hold(status, send, can_ask), hold);
                }
                let approval = early_hold(Some("waiting_action"), send, can_ask);
                assert_eq!(approval, Some(ApprovalPending));
            }
        }
    }

    #[test]
    fn every_hold_keeps_its_reported_reason() {
        assert_eq!(
            hold_name(HoldReason::DeliveryUncertain),
            "delivery_uncertain"
        );
        assert_eq!(hold_name(HoldReason::ApprovalPending), "approval_pending");
    }

    #[test]
    fn only_a_terminal_question_looks_past_the_stop_of_an_unreceived_send() {
        for (for_terminal, not_received) in [(false, false), (false, true), (true, false)] {
            assert_eq!(unconfirmed_turn(for_terminal, not_received, Some(21)), None);
        }
        assert_eq!(unconfirmed_turn(true, true, Some(21)), Some(21));
        assert_eq!(unconfirmed_turn(true, true, None), None);
    }

    #[test]
    fn a_turn_is_quiet_after_its_wait_or_for_a_stop() {
        let checkpoint = |assembling, sealed| Some(CheckpointEvidence { assembling, sealed });
        let checkpoints = [
            (None, false),
            (checkpoint(false, false), false),
            (checkpoint(true, false), false),
            (checkpoint(true, true), false),
            (checkpoint(false, true), true),
        ];
        for bits in 0..8 {
            let (stop, for_terminal, awaiting) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            for operation in [None].into_iter().chain(SENDS.map(|(_, send)| Some(send))) {
                for (checkpoint, settled) in checkpoints {
                    for age in [0, 14, 15, 899, 900] {
                        let waited = age >= 15 || operation == Some(OpenSend::Unclear);
                        let expected = if age == 900 || stop {
                            TurnQuiet::Quiet {
                                prewrite_only: false,
                            }
                        } else if waited && for_terminal && awaiting && settled {
                            TurnQuiet::Quiet {
                                prewrite_only: true,
                            }
                        } else {
                            TurnQuiet::Progressing
                        };
                        assert_eq!(
                            quiet_turn(age, stop, for_terminal, awaiting, operation, checkpoint),
                            expected
                        );
                    }
                }
            }
        }
    }
}
