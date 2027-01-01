use crate::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::resource_access::ResourcePolicyFence;
use crate::sandbox::agent_io::{
    command_key_digest, AdmittedTargetedControl, AgentActor, AgentAuthorizationRevision,
    AgentCommandEnvelope, AgentCommandSource, AgentInput, AgentOwner, AgentSourceKind,
    CommandClaim, CommandClaimRequest, CommandDispatch, CommandLane, CommandReservation,
    ControlRevisionPolicy, InterruptingMessageReservation, QueuedInputRevision,
    TargetedControlBinding, TargetedControlReservation, AGENT_IO_SCHEMA_VERSION,
};
use crate::sandbox::{store::SandboxMutationGuard, tests, AgentOperationDelivery};
use std::time::{Duration, SystemTime};

fn fixture() -> (Agent, QueuedInterruptReservation, AdmittedAgentCommand) {
    let parent = tests::sandbox();
    let mut agent = tests::agent();
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(7);
    let request = |command: AgentCommand| CommandReservation {
        binding: None,
        response_id: matches!(command, AgentCommand::Message { .. })
            .then(AgentResponseId::generate),
        envelope: AgentCommandEnvelope {
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: AgentCommandId::generate(),
            agent_id: agent.id.clone(),
            owner: AgentOwner::Person {
                subject: agent.owner.clone(),
            },
            actor: AgentActor::Human {
                subject: agent.owner.clone(),
            },
            source: AgentCommandSource {
                kind: AgentSourceKind::UserInterface,
                reference: "test".into(),
            },
            correlation_id: "test".into(),
            authorization: AgentAuthorizationRevision {
                authority_id: "test".into(),
                policy_revision: 1,
                grant_revision: None,
                replay_principal: None,
            },
            request_fingerprint: command.fingerprint().unwrap(),
            command,
            continuation: None,
        },
        key_sha256: command_key_digest("send").unwrap(),
        admitted_at: agent.created_at.clone(),
        queue_deadline: "2099-01-01T00:00:00Z".into(),
        queue_capacity: 8,
        expected_agent_revision: agent.revision,
        parent: SandboxMutationGuard::capture(&parent),
        policy: ResourcePolicyFence {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            policy_revision: 0,
        },
        authority_deadline: None,
        admission_audit: None,
    };
    let mut queued = request(AgentCommand::message("original"))
        .record(2, 0, None)
        .unwrap();
    queued.key_sha256 = command_key_digest("queue").unwrap();
    queued.revision = 2;
    queued.queued_input = Some(QueuedInputRevision {
        schema_version: 1,
        command_id: queued.receipt.envelope.command_id.clone(),
        command_revision: 2,
        text: "edited".into(),
    });
    let mut pair = InterruptingMessageReservation {
        control: TargetedControlReservation {
            command: request(AgentCommand::Interrupt),
            target: TargetedResponse {
                response_id: AgentResponseId::generate(),
                turn_sequence: 7,
            },
            observed_agent_revision: agent.revision,
            revision_policy: ControlRevisionPolicy::PairedInterrupt,
            agent_created_at: agent.created_at.clone(),
            retry_deadline: None,
        },
        message: request(priority_message(&queued, 7).unwrap()),
    };
    pair.scope_queued_key();
    let source = QueuedCancellationTarget {
        source_command_id: queued.receipt.envelope.command_id.clone(),
        response_id: queued.receipt.response_id.clone().unwrap(),
        expected_command_revision: queued.revision,
    };
    let reservation = QueuedInterruptReservation { pair, source };
    reservation.validate().unwrap();
    (agent, reservation, queued)
}

#[test]
fn send_now_eligibility_depends_on_the_originating_actor_even_when_editable() {
    use crate::sandbox::agent_io::QueuedInputView;
    let (agent, _, queued) = fixture();
    let original = &queued.receipt.envelope.actor;
    let api = AgentActor::Api {
        subject: agent.owner,
        delegation_id: None,
    };
    let now = &queued.receipt.admitted_at;
    let owner_view = QueuedInputView::for_actor(&queued, original, now).unwrap();
    let api_view = QueuedInputView::for_actor(&queued, &api, now).unwrap();
    let expired = QueuedInputView::for_actor(&queued, original, &queued.queue_deadline).unwrap();
    assert!(owner_view.editable && api_view.editable);
    assert!(owner_view.send_now_eligible);
    assert!(!api_view.send_now_eligible);
    assert!(!expired.send_now_eligible);
}

#[test]
fn queued_interrupt_preserves_latest_input_and_invalidates_exact_worker_claim() {
    let (agent, mut request, mut queued) = fixture();
    let mut lane = CommandLane {
        last_order: 2,
        ..Default::default()
    };
    let now = SystemTime::now();
    let claim = CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: "worker".into(),
        now: crate::rfc3339_at(now),
        expires_at: crate::rfc3339_at(now + Duration::from_secs(10)),
    };
    assert!(lane.claim(&mut queued, &claim).unwrap());
    let prior = lane.lease.clone();
    assert_eq!(
        request.consume(&agent, &mut queued, &mut lane),
        Err(CommandLedgerError::Conflict)
    );
    assert_eq!(lane.lease, prior);
    request.source.expected_command_revision = queued.revision;
    request.consume(&agent, &mut queued, &mut lane).unwrap();
    assert!(lane.lease.is_none());
    assert_eq!(queued.status, AgentResponseStatus::Cancelled);
    assert_eq!(
        queued.receipt.envelope.command,
        AgentCommand::message("original")
    );
    assert_eq!(
        request.pair.message.envelope.command,
        AgentCommand::Message {
            input: AgentInput::text("edited"),
            order: AgentInputOrder::InterruptAfterTurn { turn_sequence: 7 },
            metadata: Default::default(),
        }
    );
}

#[test]
fn queued_interrupt_refuses_foreign_expired_changed_and_inactive_inputs_without_mutation() {
    for case in [
        "actor",
        "expired",
        "edited",
        "inactive",
        "paused",
        "withdrawn",
        "dispatched",
        "new_turn",
    ] {
        let (mut agent, mut request, mut queued) = fixture();
        let expected = match case {
            "actor" => {
                queued.receipt.envelope.actor = AgentActor::Human {
                    subject: crate::SubjectId::new("other"),
                };
                CommandLedgerError::NotFound
            }
            "expired" => {
                queued.receipt.admitted_at = "2001-01-01T00:00:00Z".into();
                queued.queue_deadline = "2001-01-02T00:00:00Z".into();
                agent.created_at.clone_from(&queued.receipt.admitted_at);
                CommandLedgerError::Conflict
            }
            "edited" => {
                queued.queued_input.as_mut().unwrap().text = "another edit".into();
                CommandLedgerError::Conflict
            }
            "inactive" => {
                agent.conversation.active_turn = None;
                CommandLedgerError::NotAdmissible
            }
            "new_turn" => {
                agent.conversation.active_turn = Some(8);
                CommandLedgerError::NotAdmissible
            }
            "dispatched" => {
                queued.status = AgentResponseStatus::InProgress;
                queued.work.dispatch = Some(CommandDispatch {
                    claim: CommandClaim {
                        agent_id: agent.id.clone(),
                        command_id: queued.receipt.envelope.command_id.clone(),
                        holder: "worker".into(),
                        fence: 1,
                    },
                    operation_sequence: 8,
                    turn_sequence: 9,
                    runtime_generation: 1,
                    fenced_at: crate::now_rfc3339(),
                    delivery: AgentOperationDelivery::WriteConfirmed,
                });
                CommandLedgerError::Conflict
            }
            "paused" => {
                request.pair.control.command.parent.status = SandboxStatus::Paused;
                CommandLedgerError::NotAdmissible
            }
            _ => {
                queued.status = AgentResponseStatus::Cancelled;
                CommandLedgerError::Conflict
            }
        };
        let before = queued.clone();
        let mut lane = CommandLane::default();
        request
            .pair
            .control
            .agent_created_at
            .clone_from(&agent.created_at);
        assert_eq!(
            request.consume(&agent, &mut queued, &mut lane),
            Err(expected),
            "{case}"
        );
        assert_eq!(before, queued);
        assert_eq!(lane, CommandLane::default());
    }
}

#[test]
fn queued_interrupt_replay_requires_original_source_and_both_receipts() {
    let (agent, mut request, mut queued) = fixture();
    request
        .consume(&agent, &mut queued, &mut CommandLane::default())
        .unwrap();
    let control = &request.pair.control;
    assert_ne!(
        control.command.key_sha256,
        command_key_digest("send").unwrap()
    );
    let pair = AdmittedInterruptingMessage {
        control: AdmittedTargetedControl {
            record: control.command.record(3, 0, Some(7)).unwrap(),
            binding: TargetedControlBinding {
                schema_version: 1,
                command_id: control.command.envelope.command_id.clone(),
                request_fingerprint: control.fingerprint().unwrap(),
                response_id: control.target.response_id.clone(),
                response_command_id: AgentCommandId::generate(),
                turn_sequence: 7,
                expected_agent_revision: agent.revision,
                agent_created_at: agent.created_at,
            },
        },
        message: request.pair.message.record(4, 0, None).unwrap(),
    };
    let bound = request.bind(pair.clone(), queued.clone()).unwrap();
    let binding = bound.binding;
    assert_eq!(
        request.replay(pair.clone(), None, queued.clone()),
        Err(CommandLedgerError::IdempotencyConflict)
    );
    let mut corrupt = binding.clone();
    corrupt.successor_response_id = AgentResponseId::generate();
    assert_eq!(
        corrupt.validate(&pair, &queued),
        Err(CommandLedgerError::Corrupt)
    );
    request.pair.control.command.envelope.command_id = AgentCommandId::generate();
    request.pair.message.envelope.command_id = AgentCommandId::generate();
    request.pair.message.response_id = Some(AgentResponseId::generate());
    assert_eq!(
        request
            .replay(pair.clone(), Some(binding.clone()), queued.clone())
            .unwrap()
            .pair,
        pair
    );
    request.source.expected_command_revision += 1;
    assert_eq!(
        request.replay(pair, Some(binding), queued),
        Err(CommandLedgerError::IdempotencyConflict)
    );
}
