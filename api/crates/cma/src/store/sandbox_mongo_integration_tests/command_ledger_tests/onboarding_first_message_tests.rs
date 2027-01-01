use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use layer2_core::sandbox::{FirstMessageDelivery, FirstMessagePurpose, FirstMessageRecord};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{ConversationInput, ConversationInputSender, PromptResponse, TurnStopReason};
use std::time::{Duration, SystemTime};

#[path = "onboarding_first_message_tests/admission_race.rs"]
mod admission_race;
#[path = "onboarding_first_message_tests/fixture.rs"]
mod fixture;
#[path = "onboarding_first_message_tests/legacy.rs"]
mod legacy;
#[path = "onboarding_first_message_tests/lifecycle.rs"]
mod lifecycle;
#[path = "onboarding_first_message_tests/owner_lifecycle_stop.rs"]
mod owner_lifecycle_stop;
#[path = "onboarding_first_message_tests/replacement_stream.rs"]
mod replacement_stream;
#[path = "onboarding_first_message_tests/retained_setup.rs"]
mod retained_setup;
use fixture::Fixture;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn onboarding_first_message_completes_with_its_original_receipt() {
    for (purpose, desktop) in [
        (FirstMessagePurpose::Task, false),
        (FirstMessagePurpose::Setup, true),
    ] {
        let f = Fixture::new(purpose, desktop, false).await;
        let mut assembly = AgentMessageAssembly::default();
        f.start(&mut assembly).await;
        assert!(f.observe().await.target_active);
        f.update(
            &mut assembly,
            ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
        )
        .await;
        let observed = f.observe().await;
        assert_eq!(observed.response.receipt, f.original_receipt());
        assert_eq!(observed.response.status, AgentResponseStatus::Completed);
        assert!(!observed.target_active);
        let agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
        let first = agent.conversation.first_message.unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Completed);
        assert_eq!(first.purpose, Some(purpose));
        assert_eq!(first.desktop, desktop);
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn onboarding_first_message_stop_addresses_only_the_bound_turn() {
    for (purpose, desktop) in [
        (FirstMessagePurpose::Setup, false),
        (FirstMessagePurpose::Task, true),
    ] {
        let f = Fixture::new(purpose, desktop, false).await;
        let mut assembly = AgentMessageAssembly::default();
        f.start(&mut assembly).await;
        stop_bound_turn(&f, &mut assembly).await;
        f.close().await;
    }
}

async fn stop_bound_turn(f: &Fixture, assembly: &mut AgentMessageAssembly) {
    let current = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    let parent = f
        .store
        .get_sandbox(&current.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let successor = super::super::record(
        f.store
            .reserve_command(super::super::work_tests::live_request(
                &current,
                &parent,
                "successor",
            ))
            .await
            .unwrap(),
    );
    let observed = f.observe().await;
    assert!(observed.target_active && observed.runtime_support.cancel);
    let target = observed.target.unwrap();
    assert_eq!(
        target.response_id,
        *f.source.receipt.response_id.as_ref().unwrap()
    );
    assert_eq!(Some(target.turn_sequence), current.conversation.active_turn);
    let request = TargetedControlSubmission {
        agent_id: f.agent.id.clone(),
        target: target.clone(),
        expected_agent_revision: observed.agent_revision,
        command: AgentCommand::Interrupt,
        idempotency_key: "first-message-stop".into(),
    };
    let mut stale = request.clone();
    // The immediately preceding revision can still be valid during text output.
    // Use the Ready snapshot from before this turn started.
    stale.expected_agent_revision = f.agent.revision;
    assert!(stale.expected_agent_revision < observed.agent_revision);
    assert!(f
        .service
        .admit_response_control(&f.owner, "fixture", CommandSubmissionSource::Api, stale)
        .await
        .is_err());
    assert!(f
        .service
        .admit_response_control(
            &owner_context(SubjectId("other-owner".into())),
            "fixture",
            CommandSubmissionSource::Api,
            request.clone(),
        )
        .await
        .is_err());
    let control = f
        .service
        .admit_response_control(
            &f.owner,
            "fixture",
            CommandSubmissionSource::Api,
            request.clone(),
        )
        .await
        .unwrap();
    assert_eq!(control.target, target);
    f.worker
        .run_one(&control.control.receipt.command_id)
        .await
        .unwrap();
    assert_eq!(f.sends.load(Ordering::SeqCst), 2);
    assert!(matches!(
        f.effects.lock().unwrap().as_slice(),
        [
            ConversationInput::RecoverablePrompt { .. },
            ConversationInput::Cancel
        ]
    ));
    f.update(
        assembly,
        ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::Cancelled)),
    )
    .await;
    let final_response = f.observe().await;
    assert!(!final_response.target_active);
    assert_eq!(
        final_response.response.status,
        AgentResponseStatus::Cancelled
    );
    let repeated = f
        .service
        .admit_response_control(
            &f.owner,
            "fixture",
            CommandSubmissionSource::Api,
            request.clone(),
        )
        .await
        .unwrap();
    assert_eq!(repeated.control.receipt, control.control.receipt);
    f.worker
        .run_one(&repeated.control.receipt.command_id)
        .await
        .unwrap();
    assert_eq!(f.sends.load(Ordering::SeqCst), 2);
    let mut late = request;
    late.expected_agent_revision = final_response.agent_revision;
    late.idempotency_key = "late-first-message-stop".into();
    assert!(f
        .service
        .admit_response_control(&f.owner, "fixture", CommandSubmissionSource::Api, late)
        .await
        .is_err());
    assert_eq!(
        f.store
            .get_command(&successor.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(successor)
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn onboarding_first_message_reconciles_lost_native_receipt_across_workers() {
    let f = Fixture::new(FirstMessagePurpose::Task, false, true).await;
    let id = &f.source.receipt.envelope.command_id;
    f.worker.run_one(id).await.unwrap();
    let old = f.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(old.receipt, f.source.receipt);
    assert!(old.work.dispatch.is_some());
    let replacement = AgentCommandWorker::new(
        f.store.clone(),
        f.execution.clone(),
        "replacement-worker".into(),
    )
    .unwrap();
    replacement.run_one(id).await.unwrap();
    let mut assembly = AgentMessageAssembly::default();
    f.update(
        &mut assembly,
        ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(ContentChunk::new(
            ContentBlock::from("Reply after the lost acknowledgement"),
        ))),
    )
    .await;
    f.update(
        &mut assembly,
        ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
    )
    .await;
    replacement.run_one(id).await.unwrap();
    let result = f.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(result.receipt, f.source.receipt);
    assert_eq!(result.status, AgentResponseStatus::Completed);
    assert_eq!(f.sends.load(Ordering::SeqCst), 1);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn onboarding_first_message_survives_slow_startup() {
    let f = Fixture::with_preparation_age(
        FirstMessagePurpose::Setup,
        true,
        false,
        Duration::from_secs(360),
    )
    .await;
    let mut assembly = AgentMessageAssembly::default();
    f.start(&mut assembly).await;
    f.update(
        &mut assembly,
        ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
    )
    .await;
    let observed = f.observe().await;
    assert_eq!(observed.response.receipt, f.original_receipt());
    assert_eq!(observed.response.status, AgentResponseStatus::Completed);
    assert_eq!(
        f.store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    assert_eq!(f.sends.load(Ordering::SeqCst), 1);
    f.close().await;
}

fn owner_context(subject: SubjectId) -> CallerContext {
    CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(
            subject.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: subject.clone(),
            credential_id: "fixture".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: vec![],
    }
}
