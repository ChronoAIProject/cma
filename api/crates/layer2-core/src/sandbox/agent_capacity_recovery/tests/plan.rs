use super::*;
use crate::sandbox::{AgentMessageAssembly, AgentUpdateOutcome};

fn conversation(f: &Fixture) -> (AgentMessageCheckpoint, Vec<AgentLogEntry>) {
    let head = f.agent.conversation.last_seq;
    let turn = head - 10;
    let entry = |seq, kind| AgentLogEntry {
        agent_id: f.agent.id.clone(),
        seq,
        appended_at: f.agent.updated_at.clone(),
        kind,
    };
    let rows = vec![
        entry(
            turn,
            AgentLogKind::TurnStarted {
                turn_sequence: turn,
                model: None,
                origin_key: None,
            },
        ),
        entry(
            head - 2,
            AgentLogKind::AgentMessage {
                content: "partial".into(),
            },
        ),
        entry(
            head - 1,
            AgentLogKind::TurnFailed {
                turn_sequence: turn,
                failure: f.agent.failure.clone().unwrap(),
            },
        ),
        entry(
            head,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Failed,
            },
        ),
    ];
    let receipt = AgentMessageCheckpoint {
        version: 1,
        update_id: "00000000-0000-0000-0000-000000000001".into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: f.agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: f.agent.conversation.runtime_generation.unwrap(),
        active_turn: None,
        after_seq: head,
        assembly: AgentMessageAssembly::default(),
        outcome: AgentUpdateOutcome {
            appended: rows[1..].to_vec(),
            turn_closed: true,
        },
        output: None,
    };
    (receipt, rows)
}

#[test]
fn conversation_recovery_requires_the_original_closed_receipt_and_keeps_the_head() {
    let f = Fixture::new();
    let (mut receipt, mut rows) = conversation(&f);
    let context = f.context();
    assert!(matches!(
        context.plan(&rows[3], NOW),
        Err(CapacityRecoveryDisposition::FailureEvidenceMismatch)
    ));
    for from in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        rows[3].kind = AgentLogKind::StatusChanged {
            from,
            to: AgentStatus::Failed,
        };
        receipt.outcome.appended = rows[1..].to_vec();
        let plan = context
            .plan_conversation(&rows[3], &receipt, &rows, NOW)
            .unwrap();
        let next = plan.fenced_agent(&context, NOW).unwrap();
        assert_eq!(plan.original_failure(), &rows[3]);
        assert_eq!(next.conversation, f.agent.conversation);
        assert_eq!(next.status, AgentStatus::Failed);
        assert_eq!(next.failure, f.agent.failure);
        assert!(next.conversation.active_turn.is_none());
    }
}

#[test]
fn conversation_recovery_refuses_changed_checkpoints_or_captured_rows() {
    let f = Fixture::new();
    for mutation in 0..10 {
        let (mut receipt, mut rows) = conversation(&f);
        match mutation {
            0 => receipt.runtime_generation += 1,
            1 => receipt.native_conversation_id.push('x'),
            2 => receipt.outcome.turn_closed = false,
            3 => receipt.after_seq += 1,
            4 => receipt.active_turn = Some(rows[0].seq),
            5 => receipt.update_fingerprint.clear(),
            6 => {
                receipt.outcome.appended[0].kind = AgentLogKind::AgentMessage {
                    content: "other".into(),
                }
            }
            7 => rows[0].seq -= 1,
            8 => {
                rows[0].kind = AgentLogKind::TurnCompleted {
                    turn_sequence: rows[0].seq,
                }
            }
            _ => rows[0].agent_id = crate::AgentId("other-agent".into()),
        }
        assert!(
            matches!(
                f.context()
                    .plan_conversation(&rows[3], &receipt, &rows, NOW),
                Err(CapacityRecoveryDisposition::FailureEvidenceMismatch)
            ),
            "case {mutation}"
        );
    }
}

#[test]
fn conversation_recovery_refuses_unrelated_terminal_evidence_even_when_receipt_agrees() {
    let f = Fixture::new();
    for mutation in 0..10 {
        let (mut receipt, mut rows) = conversation(&f);
        match mutation {
            0 => rows[2].appended_at = LATER.into(),
            1 => rows[2].agent_id = crate::AgentId("other-agent".into()),
            2 => rows[2].seq -= 1,
            3 => {
                rows[3].kind = AgentLogKind::StatusChanged {
                    from: AgentStatus::Ready,
                    to: AgentStatus::Failed,
                }
            }
            4 => {
                rows[2].kind = AgentLogKind::TurnCompleted {
                    turn_sequence: rows[0].seq,
                }
            }
            5 => rows[1].kind = rows[2].kind.clone(),
            6 => {
                rows[3].kind = AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::Ready,
                }
            }
            _ => {
                let AgentLogKind::TurnFailed {
                    failure,
                    turn_sequence,
                } = &mut rows[2].kind
                else {
                    unreachable!()
                };
                match mutation {
                    7 => failure.class = "agent_turn_failed".into(),
                    8 => failure.detail.push('x'),
                    _ => *turn_sequence -= 1,
                }
            }
        }
        receipt.outcome.appended = rows[1..].to_vec();
        assert!(
            matches!(
                f.context()
                    .plan_conversation(&rows[3], &receipt, &rows, NOW),
                Err(CapacityRecoveryDisposition::FailureEvidenceMismatch)
            ),
            "case {mutation}"
        );
    }
}

fn failure(f: &Fixture) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: f.agent.id.clone(),
        seq: f.agent.conversation.last_seq,
        appended_at: f.agent.updated_at.clone(),
        kind: AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::PublishReady,
            failure: f.agent.failure.clone().unwrap(),
        },
    }
}

#[test]
fn storage_proposal_fences_old_writer_without_consuming_a_log_slot() {
    // Physical byte/row validation belongs to S1/S4. Domain admission itself
    // needs zero extra slots even when the original head includes reserves.
    for head in [10_000, 10_001, 10_064, 10_128] {
        let mut f = Fixture::new();
        f.agent.conversation.last_seq = head;
        f.agent
            .hydrate_operation_lease(Some(agent_lease(MajorOpKind::StartAgent, NOW)));
        let log = failure(&f);
        let plan = f.context().plan(&log, NOW).unwrap();
        let next = plan.fenced_agent(&f.context(), NOW).unwrap();
        assert_eq!(plan.source(), &f.agent);
        assert_eq!(plan.original_failure(), &log);
        assert_eq!(plan.admitted_at(), NOW);
        assert_eq!(next.conversation.last_seq, head);
        assert_eq!(next.status, AgentStatus::Failed);
        let mut expected = f.agent.clone();
        expected.revision += 1;
        expected.work.next_fence += 1;
        expected.hydrate_operation_lease(None);
        expected.updated_at = NOW.into();
        assert_eq!(next, expected);
    }
}

#[test]
fn wrong_failure_source_never_gets_an_admission_proposal() {
    for mutation in 0..5 {
        let f = Fixture::new();
        let mut log = failure(&f);
        match mutation {
            0 => log.seq -= 1,
            1 => log.agent_id = crate::ids::AgentId("another-agent".into()),
            2 => log.appended_at = LATER.into(),
            3 => {
                log.kind = AgentLogKind::Stopped {
                    reason: "owner".into(),
                }
            }
            _ => {
                log.kind = AgentLogKind::InitialPreparationFailed {
                    stage: AgentPreparationStage::PublishReady,
                    failure: TypedFailure {
                        class: AGENT_LOG_CAPACITY_FAILURE.into(),
                        detail: "changed".into(),
                    },
                }
            }
        }
        assert!(matches!(
            f.context().plan(&log, NOW),
            Err(CapacityRecoveryDisposition::FailureEvidenceMismatch)
        ));
    }
}

#[test]
fn known_abort_retry_preserves_timestamp_and_every_input_fact() {
    for phase in 0..4 {
        let mut f = Fixture::new();
        let mut first =
            FirstMessageRecord::new(&f.agent.creation_key, "fixture input", NOW).unwrap();
        match phase {
            1 => first.fail_startup(NOW.into()).unwrap(),
            2 | 3 => {
                first.fence_dispatch_for(5, 6, 7, NOW.into()).unwrap();
                if phase == 3 {
                    first.mark_write_confirmed(NOW.into()).unwrap();
                }
                f.agent.conversation.active_turn = Some(5);
            }
            _ => {}
        }
        f.agent.conversation.first_message = Some(first.clone());
        let plan = f.context().plan(&failure(&f), NOW).unwrap();
        let first_proposal = plan.fenced_agent(&f.context(), NOW).unwrap();
        let retried = plan.fenced_agent(&f.context(), LATER).unwrap();
        assert_eq!(first_proposal, retried);
        assert_eq!(retried.conversation.first_message, Some(first));
        assert_eq!(retried.conversation, f.agent.conversation);
        assert_eq!(retried.work.original_open, f.agent.work.original_open);
        assert!(retried.work.is_settled());
    }
}

#[test]
fn parent_intent_and_replaced_native_or_source_fence_stale_proposal() {
    for mutation in 0..8 {
        let mut f = Fixture::new();
        let plan = f.context().plan(&failure(&f), NOW).unwrap();
        match mutation {
            0 => f.sandbox.status = SandboxStatus::Retiring,
            1 => f.agent.requested_stop_reason = Some(AgentStopReason::Owner),
            2 => f.agent.revision += 1,
            3 => f.agent.conversation.last_seq += 1,
            4 => f.agent.work.next_fence += 1,
            5 => f.sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32)),
            6 => {
                f.sandbox
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .receipt
                    .as_mut()
                    .unwrap()
                    .storage_generation = "replaced".into()
            }
            _ => f.workspace.revision += 1,
        }
        assert!(plan.fenced_agent(&f.context(), LATER).is_err());
    }
}

#[test]
fn pending_original_work_never_gets_a_second_recovery_operation() {
    let mut f = Fixture::new();
    let original_failure = failure(&f);
    f.agent.status = AgentStatus::Ready;
    f.agent.failure = None;
    f.agent
        .hydrate_operation_lease(Some(agent_lease(MajorOpKind::StartAgent, NOW)));
    assert!(matches!(
        f.context().plan(&original_failure, NOW),
        Err(CapacityRecoveryDisposition::ContinueOriginalWork)
    ));
}
