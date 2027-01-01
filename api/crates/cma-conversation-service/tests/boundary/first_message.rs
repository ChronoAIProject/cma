#[test]
fn first_message_refuses_before_opening_the_writer() {
    use cma_conversation_service::first_message::rules::{
        first_message_write_admission as admission, FirstMessageWriteAdmission,
    };
    use cma_sandbox_domain::{
        agent_operation_delivery::AgentOperationDelivery, status::AgentStatus,
    };

    let pending = Some((19, AgentOperationDelivery::RecoveryRequired));
    assert_eq!(
        admission(AgentStatus::Paused, Some(3), pending),
        FirstMessageWriteAdmission::StatusConflict(AgentStatus::Paused)
    );
    assert_eq!(
        admission(AgentStatus::Ready, Some(0), pending),
        FirstMessageWriteAdmission::ActiveTurn
    );
    assert_eq!(
        admission(AgentStatus::Ready, None, pending),
        FirstMessageWriteAdmission::RecoveryRequired(19)
    );
    assert_eq!(
        admission(
            AgentStatus::Ready,
            None,
            Some((7, AgentOperationDelivery::DispatchFenced)),
        ),
        FirstMessageWriteAdmission::InProgress(7)
    );
    for delivery in [
        AgentOperationDelivery::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed,
        AgentOperationDelivery::RuntimeLost,
    ] {
        assert_eq!(
            admission(AgentStatus::Ready, None, Some((19, delivery))),
            FirstMessageWriteAdmission::Ready
        );
    }
    assert_eq!(
        admission(AgentStatus::Ready, None, None),
        FirstMessageWriteAdmission::Ready
    );
}

#[test]
fn recovery_keeps_the_owner_and_original_turn() {
    use cma_conversation_service::first_message::rules::{recovery_owner, recovery_turn, RecoveryTurn};
    use cma_sandbox_domain::status::AgentStatus;

    assert!(recovery_owner("a", "owner", Some(("a", "owner"))));
    assert!(!recovery_owner("a", "owner", Some(("b", "owner"))));
    assert!(!recovery_owner("a", "owner", Some(("a", "other"))));
    assert!(!recovery_owner("a", "owner", None));
    assert_eq!(recovery_turn(AgentStatus::Working, Some(13)), RecoveryTurn::ResetWorking(Some(13)));
    assert_eq!(recovery_turn(AgentStatus::Working, None), RecoveryTurn::ResetWorking(None));
    assert_eq!(recovery_turn(AgentStatus::Ready, Some(13)), RecoveryTurn::ResetReady);
    assert_eq!(recovery_turn(AgentStatus::Paused, Some(13)), RecoveryTurn::Refuse);
}

#[test]
fn first_message_refusal_keeps_the_admitted_reason() {
    use cma_conversation_service::first_message::rules::{
        first_message_refusal, FirstMessageRefusal,
    };
    use cma_types::admission::CapacityKind;
    use cma_usage::{admission::AdmissionRefusal, budget::BudgetError};

    for reason in [
        BudgetError::OwnerExhausted,
        BudgetError::TurnExhausted,
        BudgetError::Unavailable,
        BudgetError::InvalidPolicy,
        BudgetError::PlatformExhausted,
    ] {
        assert_eq!(
            first_message_refusal(AdmissionRefusal::Budget(reason)),
            FirstMessageRefusal::Budget(reason)
        );
    }
    assert_eq!(
        first_message_refusal(AdmissionRefusal::Capacity(CapacityKind::ActiveSessions)),
        FirstMessageRefusal::SessionCapacity
    );
    for refused in [
        AdmissionRefusal::Capacity(CapacityKind::Registrations),
        AdmissionRefusal::Capacity(CapacityKind::RetainedHomes),
        AdmissionRefusal::Paused,
    ] {
        assert_eq!(first_message_refusal(refused), FirstMessageRefusal::Invalid);
    }
}

#[test]
fn first_message_entry_keeps_the_original_binding() {
    use cma_conversation_service::first_message::rules::{first_message_entry, FirstMessageEntry};

    let message = String::from("the retained message");
    let binding = String::from("its scoped common binding");
    match first_message_entry(Some((&message, Some(&binding)))) {
        FirstMessageEntry::Common(record, bound) => {
            assert!(std::ptr::eq(record, &message));
            assert!(std::ptr::eq(bound, &binding));
        }
        other => panic!("expected common admission, got {other:?}"),
    }
    assert_eq!(
        first_message_entry(Some((&message, None::<&String>))),
        FirstMessageEntry::Legacy(&message)
    );
    assert_eq!(
        first_message_entry(None::<(&String, Option<&String>)>),
        FirstMessageEntry::NotConfigured
    );
}

#[test]
fn first_message_requires_exact_current_authority() {
    use cma_conversation_service::first_message::rules::{
        first_message_fence, first_message_route, first_message_worker, Dispatch, DispatchPlan,
        FirstMessageDelivery, Lease, MajorOpKind, OpExecPhase, Worker,
    };

    let worker = Worker {
        holder: "A",
        fence: 7,
    };
    let lease = Lease {
        owner: "A",
        fence: 7,
        kind: MajorOpKind::Turn,
        phase: OpExecPhase::Executing,
    };
    assert!(first_message_worker(worker, Some(lease)));
    assert!(!first_message_worker(worker, None));
    for wrong in [
        Lease {
            owner: "B",
            ..lease
        },
        Lease { fence: 8, ..lease },
        Lease {
            kind: MajorOpKind::RestartAgent,
            ..lease
        },
        Lease {
            phase: OpExecPhase::FencingRollback,
            ..lease
        },
    ] {
        assert!(!first_message_worker(worker, Some(wrong)));
    }
    let original = Dispatch {
        state: FirstMessageDelivery::DispatchFenced,
        payload: "same",
        attempt: 1,
        recovery_generation: 2,
        fence_sequence: 3,
        dispatch_generation: 4,
        turn_sequence: Some(6),
    };
    assert!(first_message_fence(Some(original), original));
    assert!(!first_message_fence(None, original));
    for wrong in [
        Dispatch {
            state: FirstMessageDelivery::Queued,
            ..original
        },
        Dispatch {
            payload: "other",
            ..original
        },
        Dispatch {
            recovery_generation: 3,
            ..original
        },
        Dispatch {
            attempt: 2,
            ..original
        },
        Dispatch {
            fence_sequence: 4,
            ..original
        },
        Dispatch {
            dispatch_generation: 5,
            ..original
        },
    ] {
        assert!(!first_message_fence(Some(wrong), original));
    }
    assert!(first_message_route(original, worker) == DispatchPlan::FenceAbandoned);
    assert!(
        first_message_route(original, Worker { fence: 4, ..worker }) == DispatchPlan::InProgress
    );
    assert!(
        first_message_route(
            Dispatch {
                state: FirstMessageDelivery::Queued,
                ..original
            },
            worker
        ) == DispatchPlan::Fence
    );
    assert!(
        first_message_route(
            Dispatch {
                state: FirstMessageDelivery::RecoveryRequired,
                ..original
            },
            worker
        ) == DispatchPlan::Recover
    );
    for state in [
        FirstMessageDelivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved,
        FirstMessageDelivery::Completed,
        FirstMessageDelivery::Failed,
    ] {
        assert!(
            first_message_route(Dispatch { state, ..original }, worker) == DispatchPlan::Accepted
        );
    }
}

#[test]
fn first_message_prompt_requires_the_retained_turn() {
    use cma_conversation_service::first_message::rules::first_message_prompt;

    let conversation = String::from("conversation");
    let (id, generation, turn) = first_message_prompt(&conversation, 15, Some(6)).unwrap();
    assert!(std::ptr::eq(id, conversation.as_str()));
    assert_eq!((generation, turn), (15, 6));
    assert_eq!(first_message_prompt(&conversation, 15, None), None);
    assert_eq!(
        first_message_prompt(&conversation, 15, Some(0)),
        Some(("conversation", 15, 0))
    );
}

#[test]
fn first_message_settles_only_the_current_turn() {
    use cma_conversation_service::first_message::rules::{
        first_message_sequence, first_message_settlement, Dispatch,
        FirstMessageDelivery, SendResult, SequencePlan, Settlement,
    };
    use cma_sandbox_domain::status::AgentStatus;

    assert!(first_message_sequence(u64::MAX, None) == SequencePlan::SequenceOverflow);
    assert!(first_message_sequence(u64::MAX - 1, Some(6)) == SequencePlan::TurnOverflow);
    assert!(
        first_message_sequence(10, None)
            == SequencePlan::Start {
                fence: 11,
                turn: 12
            }
    );
    assert!(first_message_sequence(10, Some(6)) == SequencePlan::Reuse { fence: 11, turn: 6 });
    let original = Dispatch {
        state: FirstMessageDelivery::DispatchFenced,
        payload: "same",
        attempt: 1,
        recovery_generation: 2,
        fence_sequence: 3,
        dispatch_generation: 4,
        turn_sequence: Some(6),
    };
    let settle = |current, work, send| first_message_settlement(current, original, work, send);
    assert!(settle(None, (AgentStatus::Ready, None), SendResult::Confirmed) == Settlement::Missing);
    assert!(
        settle(
            Some(Dispatch {
                recovery_generation: 3,
                ..original
            }),
            (AgentStatus::Ready, None),
            SendResult::Confirmed
        ) == Settlement::Changed
    );
    assert!(
        settle(
            Some(original),
            (AgentStatus::Working, Some(7)),
            SendResult::PreWrite
        ) == Settlement::Retry { reset_turn: false }
    );
    assert!(
        settle(
            Some(original),
            (AgentStatus::Working, Some(6)),
            SendResult::PreWrite
        ) == Settlement::Retry { reset_turn: true }
    );
    assert!(
        settle(
            Some(original),
            (AgentStatus::Paused, Some(6)),
            SendResult::PreWrite
        ) == Settlement::Retry { reset_turn: false }
    );
    assert!(
        settle(
            Some(Dispatch { turn_sequence: None, ..original }),
            (AgentStatus::Working, None),
            SendResult::PreWrite
        ) == Settlement::Retry { reset_turn: true }
    );
    assert!(
        settle(Some(original), (AgentStatus::Ready, None), SendResult::Confirmed)
            == Settlement::ConfirmWrite
    );
    assert!(
        settle(
            Some(original),
            (AgentStatus::Ready, None),
            SendResult::Ambiguous("unknown")
        ) == Settlement::Recover("unknown")
    );
    assert!(
        settle(
            Some(Dispatch {
                state: FirstMessageDelivery::Queued,
                ..original
            }),
            (AgentStatus::Ready, None),
            SendResult::Confirmed
        ) == Settlement::AlreadyQueued
    );
    assert!(
        settle(
            Some(Dispatch {
                state: FirstMessageDelivery::Completed,
                ..original
            }),
            (AgentStatus::Ready, None),
            SendResult::PreWrite
        ) == Settlement::AlreadyAccepted
    );
    assert!(
        settle(
            Some(Dispatch {
                state: FirstMessageDelivery::RecoveryRequired,
                ..original
            }),
            (AgentStatus::Ready, None),
            SendResult::Confirmed
        ) == Settlement::AlreadyRecovering
    );
}

#[test]
fn trigger_delivery_keeps_first_message_custody() {
    use cma_conversation_service::first_message::rules::{
        trigger_delivery, FirstMessageDelivery, TriggerFence, TriggerOperation, TriggerProjection,
    };
    use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
    let fence = TriggerFence { state: FirstMessageDelivery::DispatchFenced, sequence: 5, turn: Some(9) };
    let exact = TriggerOperation { delivery: AgentOperationDelivery::ExecutionObserved, sequence: 5, turn: 9 };
    assert_eq!(trigger_delivery(5, Some(&1u8), fence, Some(exact)), TriggerProjection::ObserveExecution);
    assert_eq!(trigger_delivery::<u8>(5, None, fence, Some(exact)), TriggerProjection::Ignore);
    assert_eq!(trigger_delivery(6, Some(&1u8), fence, Some(exact)), TriggerProjection::Ignore);
    assert_eq!(trigger_delivery(5, Some(&1u8), fence, None), TriggerProjection::Conflict);
    assert_eq!(trigger_delivery(5, Some(&1u8), fence, Some(TriggerOperation { turn: 8, ..exact })), TriggerProjection::Conflict);
    assert_eq!(trigger_delivery(5, Some(&1u8), TriggerFence { state: FirstMessageDelivery::ExecutionObserved, ..fence }, None), TriggerProjection::Ignore);
    assert_eq!(trigger_delivery(5, Some(&1u8), fence, Some(TriggerOperation { delivery: AgentOperationDelivery::RecoveryRequired, ..exact })), TriggerProjection::Recover);
}

#[test]
fn trigger_fence_preserves_first_message_and_claim() {
    use cma_conversation_service::first_message::rules::{trigger_first_fence, TriggerDispatchFence};

    let mut first = 11u8;
    let fence = trigger_first_fence(Some((39, 38)), Some(&mut first), 35).unwrap();
    assert_eq!(fence.turn_sequence, 39);
    assert_eq!(fence.operation_sequence, 38);
    assert_eq!(fence.claim_fence, 35);
    *fence.first = 15;
    assert_eq!(first, 15);
    assert_eq!(trigger_first_fence(None, Some(11u8), 35), None::<TriggerDispatchFence<u8>>);
    assert_eq!(trigger_first_fence(Some((39, 38)), None::<u8>, 35), None);
}

#[test]
fn abandoned_recovery_preserves_the_first_message() {
    use cma_conversation_service::first_message::rules::abandoned_first_message_record;

    let mut retained = 41u64;
    let selected = abandoned_first_message_record(Some(&mut retained)).unwrap();
    assert_eq!(*selected, 41);
    *selected = 42;
    assert_eq!(retained, 42);
    assert_eq!(
        abandoned_first_message_record::<u64>(None),
        Err("first message disappeared")
    );
}
