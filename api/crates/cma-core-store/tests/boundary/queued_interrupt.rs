use cma_core_store::agent_commands::queued_interrupt::{
    retained_promotion,
    rules::{
        promoted_source, promotion_place_is_free, stored_promotion, PromotedSource, StoredPromotion,
    },
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::ResourcePolicyFence,
    sandbox::{
        agent_io::{
            command_key_digest, AgentActor, AgentAuthorizationRevision, AgentCommand,
            AgentCommandEnvelope, AgentCommandPolicy as _, AgentCommandSource, AgentOwner,
            AgentSourceKind, CommandLedgerError, CommandReservation, ControlRevisionPolicy,
            InterruptingMessageReservation, QueuedCancellationTarget, QueuedInterruptReservation,
            TargetedControlReservation, TargetedResponse, AGENT_IO_SCHEMA_VERSION,
        },
        store::SandboxMutationGuard,
    },
};
use mongodb::bson::{doc, serialize_to_bson};

use crate::retained_decisions::{agent, sandbox};

pub(super) fn command(command: AgentCommand) -> CommandReservation {
    let (parent, agent) = (sandbox(), agent());
    CommandReservation {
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
    }
}

fn promotion() -> QueuedInterruptReservation {
    let agent = agent();
    QueuedInterruptReservation {
        pair: InterruptingMessageReservation {
            control: TargetedControlReservation {
                command: command(AgentCommand::Interrupt),
                target: TargetedResponse {
                    response_id: AgentResponseId::generate(),
                    turn_sequence: 7,
                },
                observed_agent_revision: agent.revision,
                revision_policy: ControlRevisionPolicy::PairedInterrupt,
                agent_created_at: agent.created_at,
                retry_deadline: None,
            },
            message: command(AgentCommand::message("next")),
        },
        source: QueuedCancellationTarget {
            source_command_id: AgentCommandId::generate(),
            response_id: AgentResponseId::generate(),
            expected_command_revision: 2,
        },
    }
}

#[test]
fn a_repeat_promotes_the_stored_message_only() {
    assert_eq!(
        stored_promotion(false, false, None),
        StoredPromotion::Without
    );
    assert_eq!(stored_promotion(true, true, None), StoredPromotion::Compare);
    assert_eq!(
        stored_promotion(true, true, Some(true)),
        StoredPromotion::Keep
    );
    assert_eq!(
        stored_promotion(true, true, Some(false)),
        StoredPromotion::Conflict
    );

    let request = promotion();
    let binding = request.binding_for().unwrap();
    let plain = doc! {};
    let stored = doc! {"queued_interrupt": serialize_to_bson(&binding).unwrap()};
    let conflict = CommandLedgerError::IdempotencyConflict;
    assert_eq!(retained_promotion(&plain, None), Ok(None));
    assert_eq!(
        retained_promotion(&stored, Some(&request)),
        Ok(Some(binding))
    );
    assert_eq!(
        retained_promotion(&plain, Some(&request)),
        Err(conflict.clone())
    );
    assert_eq!(retained_promotion(&stored, None), Err(conflict.clone()));

    let mut later = request.clone();
    later.source.expected_command_revision += 1;
    assert_eq!(
        retained_promotion(&stored, Some(&later)),
        Err(conflict.clone())
    );
    let mut other = request.clone();
    other.source.source_command_id = AgentCommandId::generate();
    assert_eq!(retained_promotion(&stored, Some(&other)), Err(conflict));

    let damaged = doc! {"queued_interrupt": {"schema_version": 1}};
    assert_eq!(
        retained_promotion(&damaged, Some(&request)),
        Err(CommandLedgerError::Corrupt)
    );
    // Without a requested promotion the stored value is not read at all.
    assert_eq!(
        retained_promotion(&damaged, None),
        Err(CommandLedgerError::IdempotencyConflict)
    );
}

#[test]
fn only_a_new_promotion_withdraws_its_message() {
    assert_eq!(promoted_source(true, true), PromotedSource::Return);
    assert_eq!(promoted_source(true, false), PromotedSource::Withdraw);
    assert_eq!(promoted_source(false, true), PromotedSource::Corrupt);
    assert_eq!(promoted_source(false, false), PromotedSource::NotFound);
}

#[test]
fn one_message_waits_behind_the_turn() {
    assert!(promotion_place_is_free(false));
    assert!(!promotion_place_is_free(true));
}
