//! Every name that the worker rules give to a value of another owner, and every field that a comparison covers.
use super::*;
use layer2_core::budget::BudgetError;
use layer2_core::sandbox::{
    agent_io::{CommandFailure, CommandLease, CommandObservation, QueuedInputRevision},
    AgentOperationKind, AgentStatus, QueuedMessageState,
};
use record::*;
use run_rules::{FundingAnswer, Readiness, ReconcileEnd};
use waiting_rules::{WorkKind, WorkState};

fn command() -> AdmittedAgentCommand {
    let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
    let command = store.state.lock().unwrap().command.clone();
    command
}

#[test]
fn every_command_has_its_kind() {
    let mut envelope = command().receipt.envelope;
    let input = layer2_core::sandbox::agent_io::AgentInput::text("text");
    for (command, interactive, other) in [
        (
            AgentCommand::message("text"),
            WorkKind::Followup,
            WorkKind::Other,
        ),
        (
            AgentCommand::Steer { input },
            WorkKind::Other,
            WorkKind::Other,
        ),
        (
            AgentCommand::Interrupt,
            WorkKind::Interrupt,
            WorkKind::Interrupt,
        ),
        (
            AgentCommand::AnswerApproval {
                approval_id: "approval".into(),
                decision: layer2_core::sandbox::AgentApprovalDecision::Allow,
            },
            WorkKind::Other,
            WorkKind::Other,
        ),
    ] {
        envelope.command = command;
        for source in SOURCES {
            envelope.source.kind = source;
            let person = matches!(
                source,
                AgentSourceKind::UserInterface | AgentSourceKind::Api
            );
            let expected = if person { interactive } else { other };
            assert_eq!(work_kind(&envelope), expected, "{source:?}");
        }
    }
}

const SOURCES: [AgentSourceKind; 5] = [
    AgentSourceKind::UserInterface,
    AgentSourceKind::Api,
    AgentSourceKind::Trigger,
    AgentSourceKind::Onboarding,
    AgentSourceKind::Channel,
];

#[test]
fn every_status_has_its_state() {
    for (status, state) in [
        (AgentResponseStatus::Queued, WorkState::Queued),
        (AgentResponseStatus::InProgress, WorkState::Running),
        (AgentResponseStatus::WaitingAction, WorkState::Running),
        (AgentResponseStatus::Completed, WorkState::Ended),
        (AgentResponseStatus::Failed, WorkState::Ended),
        (AgentResponseStatus::Cancelled, WorkState::Ended),
    ] {
        assert_eq!(work_state(status), state);
        assert_eq!(status.is_terminal(), state == WorkState::Ended);
    }
}

#[test]
fn every_sender_has_its_name() {
    use pacing_rules::{Actor, Source};
    let mut envelope = command().receipt.envelope;
    let subject = SubjectId::new("owner");
    for (actor, actor_name) in [
        (
            AgentActor::Human {
                subject: subject.clone(),
            },
            Actor::Human,
        ),
        (
            AgentActor::Api {
                subject: subject.clone(),
                delegation_id: None,
            },
            Actor::Api,
        ),
        (
            AgentActor::Trigger {
                subject,
                launch_id: layer2_core::LaunchId::generate(),
            },
            Actor::Other,
        ),
        (
            AgentActor::Channel {
                bridge_id: "bridge".into(),
                grant_id: "grant".into(),
                platform: "platform".into(),
                chat_id: "chat".into(),
                sender_id: "sender".into(),
            },
            Actor::Channel,
        ),
    ] {
        envelope.actor = actor;
        for (source, source_name) in SOURCES.into_iter().zip([
            Source::UserInterface,
            Source::Api,
            Source::Other,
            Source::Other,
            Source::Channel,
        ]) {
            envelope.source.kind = source;
            for (command, message) in [
                (AgentCommand::message("text"), true),
                (AgentCommand::Interrupt, false),
            ] {
                envelope.command = command;
                let named = sender(&envelope);
                assert_eq!(
                    (named.actor, named.source, named.message),
                    (actor_name, source_name, message)
                );
            }
        }
    }
}

/// Apply one change to a copy and expect that the comparison sees it.
fn sees<T: Clone>(base: &T, same: fn(&T, &T) -> bool, changes: Vec<fn(&mut T)>) {
    assert!(same(base, &base.clone()));
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = base.clone();
        change(&mut other);
        assert!(!same(base, &other), "change {index}");
        assert!(!same(&other, base), "change {index}");
    }
}

#[test]
fn a_receipt_is_the_same_only_in_every_field() {
    let base = command().receipt;
    // A new field must be named here and changed below.
    let AdmissionReceipt {
        envelope:
            AgentCommandEnvelope {
                continuation: _,
                schema_version: _,
                command_id: _,
                agent_id: _,
                owner: _,
                actor: _,
                source: _,
                correlation_id: _,
                request_fingerprint: _,
                authorization: _,
                command: _,
            },
        response_id: _,
        admitted_at: _,
        agent_order: _,
        event_cursor: _,
    } = &base;
    assert!(base.envelope.continuation.is_none());
    sees(
        &base,
        same_receipt,
        vec![
            |receipt| {
                receipt.envelope.continuation =
                    Some(layer2_core::sandbox::agent_io::ExternalEventContinuation {
                        parent_command_id: AgentCommandId::generate(),
                        parent_response_id: AgentResponseId::generate(),
                        parent_fingerprint: "a".repeat(64),
                        binding_generation: 1,
                        source_generation: None,
                        source_expires_at: 1,
                        artifact_id: "artifact".into(),
                        source_proof: serde_json::Value::Null,
                    })
            },
            |receipt| receipt.envelope.schema_version += 1,
            |receipt| receipt.envelope.command_id = AgentCommandId::generate(),
            |receipt| receipt.envelope.agent_id = AgentId::generate(),
            |receipt| {
                receipt.envelope.owner = AgentOwner::Person {
                    subject: SubjectId::new("other"),
                }
            },
            |receipt| {
                receipt.envelope.actor = AgentActor::Human {
                    subject: SubjectId::new("other"),
                }
            },
            |receipt| receipt.envelope.source.kind = AgentSourceKind::UserInterface,
            |receipt| receipt.envelope.source.reference = "other".into(),
            |receipt| receipt.envelope.correlation_id = "other".into(),
            |receipt| receipt.envelope.request_fingerprint = "other".into(),
            |receipt| receipt.envelope.authorization.authority_id = "other".into(),
            |receipt| receipt.envelope.authorization.policy_revision += 1,
            |receipt| receipt.envelope.authorization.grant_revision = Some(1),
            |receipt| receipt.envelope.authorization.replay_principal = Some("other".into()),
            |receipt| receipt.envelope.command = AgentCommand::message("other"),
            |receipt| receipt.response_id = None,
            |receipt| receipt.admitted_at = "2030-01-01T00:00:00Z".into(),
            |receipt| receipt.agent_order += 1,
            |receipt| receipt.event_cursor += 1,
        ],
    );
}

fn claim(command: &AdmittedAgentCommand) -> CommandClaim {
    CommandClaim {
        agent_id: command.receipt.envelope.agent_id.clone(),
        command_id: command.receipt.envelope.command_id.clone(),
        holder: "worker".into(),
        fence: 7,
    }
}

#[test]
fn a_record_is_the_same_only_in_every_field() {
    let mut base = command();
    let claim = claim(&base);
    base.work.lease = Some(CommandLease {
        claim: claim.clone(),
        expires_at: "2030-01-01T00:00:00Z".into(),
    });
    base.work.observation = Some(CommandObservation {
        event_cursor: 3,
        delivery: AgentOperationDelivery::DispatchFenced,
    });
    base.work.failure = Some(CommandFailure {
        code: CommandFailureCode::QueueTimeout,
        at: "2030-01-01T00:00:00Z".into(),
    });
    // A new field must be named here and changed below.
    let AdmittedAgentCommand {
        queued_input: _,
        receipt: _,
        key_sha256: _,
        queue_deadline: _,
        status: _,
        revision: _,
        target_turn: _,
        work:
            CommandWorkState {
                deferred_attempts: _,
                lease: _,
                dispatch: _,
                failure: _,
                observation: _,
            },
    } = &base;
    sees(
        &base,
        same_record,
        vec![
            |record| {
                record.queued_input = Some(QueuedInputRevision {
                    schema_version: 1,
                    command_id: record.receipt.envelope.command_id.clone(),
                    command_revision: 2,
                    text: "text".into(),
                })
            },
            |record| record.receipt.agent_order += 1,
            |record| record.key_sha256 = "b".repeat(64),
            |record| record.queue_deadline = "2030-01-01T00:00:00Z".into(),
            |record| record.status = AgentResponseStatus::Cancelled,
            |record| record.revision += 1,
            |record| record.target_turn = Some(1),
            |record| record.work.lease = None,
            |record| record.work.lease.as_mut().unwrap().claim.fence += 1,
            |record| record.work.lease.as_mut().unwrap().claim.holder = "other".into(),
            |record| record.work.lease.as_mut().unwrap().expires_at.push('0'),
            |record| record.work.dispatch = Some(dispatch(record)),
            |record| {
                let dispatch = dispatch(record);
                record.work.deferred_attempts.push(
                    layer2_core::sandbox::agent_io::DeferredCommandAttempt {
                        dispatch,
                        fingerprint: "a".repeat(64),
                        failure_cursor: 1,
                        failed_at: "2030-01-01T00:00:00Z".into(),
                        retry_after: "2030-01-01T00:00:10Z".into(),
                    },
                )
            },
            |record| record.work.failure = None,
            |record| record.work.failure.as_mut().unwrap().at.push('0'),
            |record| record.work.observation = None,
            |record| record.work.observation.as_mut().unwrap().event_cursor += 1,
        ],
    );
}

fn dispatch(command: &AdmittedAgentCommand) -> CommandDispatch {
    CommandDispatch {
        claim: claim(command),
        operation_sequence: 1,
        turn_sequence: 2,
        runtime_generation: 1,
        fenced_at: "2030-01-01T00:00:00Z".into(),
        delivery: AgentOperationDelivery::DispatchFenced,
    }
}

#[test]
fn every_readiness_has_its_name() {
    for (answer, name) in [
        (CommandReadiness::Ready, Readiness::Ready),
        (CommandReadiness::NeedsPreparation, Readiness::Preparation),
        (
            CommandReadiness::WaitingForActiveTurn,
            Readiness::ActiveTurn,
        ),
        (CommandReadiness::Retry, Readiness::Other),
        (CommandReadiness::WaitingForAttachment, Readiness::Other),
        (
            CommandReadiness::Reject(CommandFailureCode::QueueTimeout),
            Readiness::Other,
        ),
    ] {
        assert_eq!(readiness(answer), name);
    }
}

#[test]
fn only_a_stale_claim_has_its_own_name() {
    use CommandLedgerError as Error;
    assert_eq!(reconcile_end::<()>(&Ok(())), ReconcileEnd::Done);
    for error in [
        Error::Budget(BudgetError::OwnerExhausted),
        Error::OwnerBudgetExhausted { reset_at: 7 },
        Error::AdmissionPaused,
        Error::SessionCapacityUnavailable,
        Error::ApprovalRequiresExternalCaller,
        Error::Invalid,
        Error::NotFound,
        Error::IdempotencyConflict,
        Error::Conflict,
        Error::ControlBusy,
        Error::KnownAborted,
        Error::StaleClaim,
        Error::NotAdmissible,
        Error::QueueFull,
        Error::Corrupt,
        Error::Unavailable,
    ] {
        let name = match &error {
            Error::StaleClaim => ReconcileEnd::StaleClaim,
            // A new refusal must be named here and above.
            Error::Budget(_)
            | Error::OwnerBudgetExhausted { .. }
            | Error::AdmissionPaused
            | Error::SessionCapacityUnavailable
            | Error::ApprovalRequiresExternalCaller
            | Error::Invalid
            | Error::NotFound
            | Error::IdempotencyConflict
            | Error::Conflict
            | Error::ControlBusy
            | Error::KnownAborted
            | Error::NotAdmissible
            | Error::QueueFull
            | Error::Corrupt
            | Error::Unavailable => ReconcileEnd::Refused,
        };
        assert_eq!(reconcile_end::<()>(&Err(error)), name);
    }
}

#[test]
fn a_settlement_of_money_has_three_answers() {
    type Answer = Result<Result<(), u8>, u8>;
    for (answer, name) in [
        (Answer::Ok(Ok(())), FundingAnswer::Settled),
        (Answer::Ok(Err(1)), FundingAnswer::Refused),
        (Answer::Err(1), FundingAnswer::Late),
    ] {
        assert_eq!(funding_answer(&answer), name);
    }
}

#[test]
fn every_operation_has_its_name() {
    for blocks in [false, true] {
        for kind in [
            AgentOperationKind::SendMessage,
            AgentOperationKind::Steer,
            AgentOperationKind::Interrupt,
            AgentOperationKind::AnswerApproval,
            AgentOperationKind::UpdateSettings,
            AgentOperationKind::RefreshContext,
        ] {
            let name = match kind {
                AgentOperationKind::Interrupt => LastOperation::Stop { blocks },
                // A new kind must be named here and above.
                AgentOperationKind::SendMessage
                | AgentOperationKind::Steer
                | AgentOperationKind::AnswerApproval
                | AgentOperationKind::UpdateSettings
                | AgentOperationKind::RefreshContext => LastOperation::Other { blocks },
            };
            assert_eq!(named_operation(kind, blocks), name);
        }
    }
}

#[test]
fn only_a_delivered_message_is_done() {
    for (state, waits) in [
        (QueuedMessageState::Queued, true),
        (QueuedMessageState::DispatchFenced, true),
        (QueuedMessageState::Delivered, false),
        (QueuedMessageState::RecoveryRequired, true),
    ] {
        assert_eq!(undelivered(state), waits);
    }
}

#[test]
fn every_agent_state_has_its_name() {
    use discovery_rules::HeadState;
    for (status, name) in [
        (AgentStatus::Starting, HeadState::Live),
        (AgentStatus::Ready, HeadState::Live),
        (AgentStatus::Working, HeadState::Working),
        (AgentStatus::WaitingApproval, HeadState::Live),
        (AgentStatus::Paused, HeadState::Live),
        (AgentStatus::Stopping, HeadState::Ended),
        (AgentStatus::Stopped, HeadState::Ended),
        (AgentStatus::Restarting, HeadState::Ended),
        (AgentStatus::Deleting, HeadState::Ended),
        (AgentStatus::Failed, HeadState::Ended),
        (AgentStatus::Deleted, HeadState::Ended),
    ] {
        assert_eq!(head_state(status), name, "{status:?}");
    }
}
