use cma_conversation_domain::queued_input_rules::{QueuedInputCommand, QueuedInputStatus};
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{
            queued_cancellation_eligible, queued_input, queued_input_editable_actor,
            AdmissionReceipt, AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision,
            AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentContent, AgentInput,
            AgentOwner, AgentResponseStatus, AgentSourceKind, CommandClaim, CommandDispatch,
            CommandFailure, CommandFailureCode, CommandLease, CommandObservation, CommandWorkState,
            ExternalEventContext, ExternalEventContinuation, AGENT_IO_SCHEMA_VERSION,
            GUILD_LAUNCH_AUTHORITY_PREFIX,
        },
        AgentApprovalDecision, AgentOperationDelivery,
    },
    AgentId, LaunchId, SubjectId,
};

const AT: &str = "2026-01-01T00:00:00Z";

fn record(command: AgentCommand) -> AdmittedAgentCommand {
    AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: AgentCommandId("command".into()),
                agent_id: AgentId("agent".into()),
                owner: AgentOwner::Person {
                    subject: SubjectId::new("owner"),
                },
                actor: human(),
                source: AgentCommandSource {
                    kind: AgentSourceKind::UserInterface,
                    reference: "test".into(),
                },
                correlation_id: "correlation".into(),
                request_fingerprint: "a".repeat(64),
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "personal-owner".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command,
            },
            response_id: None,
            admitted_at: AT.into(),
            agent_order: 1,
            event_cursor: 1,
        },
        key_sha256: "b".repeat(64),
        queue_deadline: "2026-01-01T00:02:00Z".into(),
        status: AgentResponseStatus::Queued,
        revision: 1,
        target_turn: None,
        work: CommandWorkState::default(),
    }
}

fn message() -> AdmittedAgentCommand {
    record(AgentCommand::message("Queued input."))
}

fn human() -> AgentActor {
    AgentActor::Human {
        subject: SubjectId::new("owner"),
    }
}

fn channel() -> AgentActor {
    AgentActor::Channel {
        bridge_id: "bridge".into(),
        grant_id: "grant".into(),
        platform: "chat".into(),
        chat_id: "room".into(),
        sender_id: "sender".into(),
    }
}

fn claim() -> CommandClaim {
    CommandClaim {
        agent_id: AgentId("agent".into()),
        command_id: AgentCommandId("command".into()),
        holder: "worker".into(),
        fence: 1,
    }
}

#[test]
fn every_stored_command_actor_and_status_keeps_its_own_name() {
    for (command, name, open) in [
        (
            AgentCommand::message("Queued input."),
            QueuedInputCommand::Message,
            true,
        ),
        (
            AgentCommand::Steer {
                input: AgentInput::text("Queued input."),
            },
            QueuedInputCommand::Steer,
            false,
        ),
        (
            AgentCommand::Interrupt,
            QueuedInputCommand::Interrupt,
            false,
        ),
        (
            AgentCommand::AnswerApproval {
                approval_id: "approval".into(),
                decision: AgentApprovalDecision::Allow,
            },
            QueuedInputCommand::AnswerApproval,
            false,
        ),
    ] {
        let record = record(command);
        assert_eq!(queued_input(&record).command, name);
        assert_eq!(queued_input_editable_actor(&record), open, "{name:?}");
        assert_eq!(queued_cancellation_eligible(&record), open, "{name:?}");
    }
    for (actor, editable) in [
        (human(), true),
        (
            AgentActor::Api {
                subject: SubjectId::new("owner"),
                delegation_id: Some("delegation".into()),
            },
            true,
        ),
        (
            AgentActor::Trigger {
                subject: SubjectId::new("owner"),
                launch_id: LaunchId("launch".into()),
            },
            false,
        ),
        (channel(), false),
    ] {
        let mut record = message();
        record.receipt.envelope.actor = actor.clone();
        assert_eq!(queued_input(&record).actor, &actor);
        assert_eq!(queued_input_editable_actor(&record), editable, "{actor:?}");
        assert!(queued_cancellation_eligible(&record), "{actor:?}");
        record.status = AgentResponseStatus::WaitingAction;
        assert_eq!(
            queued_cancellation_eligible(&record),
            matches!(actor, AgentActor::Channel { .. }),
            "{actor:?}"
        );
    }
    for (status, name, cancellable) in [
        (AgentResponseStatus::Queued, QueuedInputStatus::Queued, true),
        (
            AgentResponseStatus::InProgress,
            QueuedInputStatus::InProgress,
            false,
        ),
        (
            AgentResponseStatus::WaitingAction,
            QueuedInputStatus::WaitingAction,
            false,
        ),
        (
            AgentResponseStatus::Completed,
            QueuedInputStatus::Completed,
            false,
        ),
        (
            AgentResponseStatus::Failed,
            QueuedInputStatus::Failed,
            false,
        ),
        (
            AgentResponseStatus::Cancelled,
            QueuedInputStatus::Cancelled,
            false,
        ),
    ] {
        let mut record = message();
        record.status = status;
        assert_eq!(queued_input(&record).status, name);
        assert_eq!(
            queued_cancellation_eligible(&record),
            cancellable,
            "{name:?}"
        );
    }
}

#[test]
fn each_stored_fact_reaches_its_own_field() {
    // Order: launch grant, continuation, external event, dispatched, observed, failed, targeted, untouched.
    let facts = |record: &AdmittedAgentCommand| {
        let input = queued_input(record);
        [
            input.launch_grant,
            input.continuation,
            input.external_event,
            input.dispatched,
            input.observed,
            input.failed,
            input.targeted,
            input.untouched,
        ]
    };
    let plain = [false, false, false, false, false, false, false, true];
    assert_eq!(facts(&message()), plain);

    let mut launch = message();
    launch.receipt.envelope.authorization.authority_id =
        format!("{GUILD_LAUNCH_AUTHORITY_PREFIX}grant");
    assert_eq!(
        facts(&launch),
        [true, false, false, false, false, false, false, true]
    );

    let mut continued = message();
    continued.receipt.envelope.continuation = Some(ExternalEventContinuation {
        parent_command_id: AgentCommandId("parent".into()),
        parent_response_id: layer2_core::ids::AgentResponseId("response".into()),
        parent_fingerprint: "c".repeat(64),
        binding_generation: 1,
        source_generation: None,
        source_expires_at: 1,
        artifact_id: "artifact".into(),
        source_proof: serde_json::Value::Null,
    });
    assert_eq!(
        facts(&continued),
        [false, true, false, false, false, false, false, true]
    );

    let mut event = message();
    let AgentCommand::Message { input, .. } = &mut event.receipt.envelope.command else {
        unreachable!("the fixture is a message")
    };
    input.content.push(AgentContent::ExternalEvent {
        context: external_event(),
    });
    assert_eq!(
        facts(&event),
        [false, false, true, false, false, false, false, true]
    );

    let mut dispatched = message();
    dispatched.work.dispatch = Some(CommandDispatch {
        claim: claim(),
        operation_sequence: 1,
        turn_sequence: 1,
        runtime_generation: 1,
        fenced_at: AT.into(),
        delivery: AgentOperationDelivery::DispatchFenced,
    });
    assert_eq!(
        facts(&dispatched),
        [false, false, false, true, false, false, false, false]
    );

    let mut observed = message();
    observed.work.observation = Some(CommandObservation {
        event_cursor: 1,
        delivery: AgentOperationDelivery::ExecutionObserved,
    });
    assert_eq!(
        facts(&observed),
        [false, false, false, false, true, false, false, false]
    );

    let mut failed = message();
    failed.work.failure = Some(CommandFailure {
        code: CommandFailureCode::QueueTimeout,
        at: AT.into(),
    });
    assert_eq!(
        facts(&failed),
        [false, false, false, false, false, true, false, false]
    );

    let mut targeted = message();
    targeted.target_turn = Some(1);
    assert_eq!(
        facts(&targeted),
        [false, false, false, false, false, false, true, true]
    );

    let mut leased = message();
    leased.work.lease = Some(CommandLease {
        claim: claim(),
        expires_at: AT.into(),
    });
    assert_eq!(
        facts(&leased),
        [false, false, false, false, false, false, false, false]
    );
}

fn external_event() -> ExternalEventContext {
    ExternalEventContext {
        provider_conversation_id: None,
        source_id: "source".into(),
        conversation_id: "conversation".into(),
        event_id: "event".into(),
        reference: "reference".into(),
        payload: serde_json::Value::Null,
    }
}
