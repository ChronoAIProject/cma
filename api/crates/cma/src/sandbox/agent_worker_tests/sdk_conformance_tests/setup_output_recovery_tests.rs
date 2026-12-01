use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::resource_access::ResourceAccessService;
use layer2_core::sandbox::agent_io::{
    AgentCommand, AgentCommandService, AgentCommandStore, AgentResponseStatus, CommandSubmission,
    CommandSubmissionSource,
};
use layer2_core::sandbox::{
    AgentConversationError, AgentMessageAssembly, AgentUpdateOutcome, AgentUpdateRecorder,
};
use layer3_adapter::{
    PromptIdentity, RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate,
};
use tokio::sync::Notify;

use crate::sandbox::agent_worker_tests::first_message_cases::enable_startup_budget;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture;

const SETUP: &str = "Report Workspace readiness";
const APPEND: &str = "Reply to the owner";

pub(super) async fn setup_output_conflict_releases_original_queued_append() {
    tokio::time::timeout(Duration::from_secs(25), exercise_setup_output_conflict())
        .await
        .expect("recovery must release the queued append without a sweep");
}

async fn exercise_setup_output_conflict() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(&uri).await.unwrap()).await;
    enable_startup_budget(&fixture.database).await;
    let h = &fixture.harness;
    let admitted = fixture.admit("sdk-setup-output", Some(SETUP)).await;

    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let agent = fixture.stored(&admitted.id).await;
    let command = fixture.command(&agent).await.unwrap();
    let setup_id = layer2_core::ids::AgentCommandId(command.get_str("_id").unwrap().to_owned());
    let original = h
        .store
        .get_command(&setup_id)
        .await
        .unwrap()
        .unwrap()
        .receipt;
    let target = Harness::target(&agent);
    let owner = fixture.authority(&agent).await;
    let fence = h
        .store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .unwrap()
        .attachment
        .authority_fence;
    fixture.detach(&owner);
    let stale_recording = Arc::new(StaleRecording::default());
    let setup_writes = Arc::new(AtomicUsize::new(0));
    let setup_written = Arc::new(Notify::new());
    let release_writer = Arc::new(Notify::new());
    let input = ConversationInputSender::spawn(1, {
        let (writes, written, release) = (
            setup_writes.clone(),
            setup_written.clone(),
            release_writer.clone(),
        );
        move |message| {
            let (writes, written, release) = (writes.clone(), written.clone(), release.clone());
            async move {
                assert!(matches!(
                    message,
                    ConversationInput::RecoverablePrompt { .. }
                ));
                writes.fetch_add(1, Ordering::SeqCst);
                written.notify_one();
                release.notified().await;
                Ok(())
            }
        }
    });
    let (send, updates) = mpsc::channel(2);
    owner
        .run(async {
            let old = h
                .registry
                .attach(
                    agent.id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    fence,
                    agent.capabilities.clone(),
                    input,
                    updates,
                    stale_recording.clone(),
                )
                .unwrap();
            h.registry.publish_and_activate(&old).unwrap();
        })
        .await
        .unwrap();
    let (event, mut stale_acknowledgements) = output(&target, 1, None);
    send.send(event).await.unwrap();
    stale_recording.entered.notified().await;

    let first_worker = command_worker_for_startup(&h, "setup-command").await;
    let dispatch = tokio::spawn({
        let setup_id = setup_id.clone();
        let owner = owner.clone();
        async move {
            owner
                .run(first_worker.run_scheduled(&setup_id))
                .await
                .unwrap()
        }
    });
    setup_written.notified().await;
    let working = h.stored(&agent.id).await;
    let setup_turn = working.conversation.active_turn.unwrap();
    let authority = Arc::new(v2_tests::Authority(agent.owner.clone()));
    let commands = AgentCommandService::new(
        h.store.clone(),
        Arc::new(ResourceAccessService::new(
            h.store.clone(),
            authority.clone(),
        )),
        authority,
    );
    let (_, context) = projection_components(&h, None).await;
    let command_worker = v2_tests::command_worker_for_live_registry(&h, context, "queued-append");
    let admitted = commands
        .admit(
            &v2_tests::context(&agent.owner),
            "local-sdk-conformance",
            CommandSubmissionSource::Api,
            CommandSubmission {
                agent_id: agent.id.clone(),
                command: AgentCommand::message(APPEND),
                idempotency_key: "queued-during-setup".into(),
                expected_agent_revision: None,
                requested_model: None,
            },
        )
        .await
        .unwrap();
    let command_id = admitted.receipt.command_id;
    owner
        .run(command_worker.run_scheduled(&command_id))
        .await
        .unwrap()
        .unwrap();
    let queued = h.store.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert!(queued.work.dispatch.is_none());

    // The initial write definitively conflicts after setup becomes active. The
    // recorder must reject the stale assembly and leave the receipt unacked.
    stale_recording.release.notify_one();
    send.closed().await;
    assert!(stale_acknowledgements.recv().await.is_none());
    assert!(!h.registry.target_is_attached(&target));
    let bound = h.store.get_command(&setup_id).await.unwrap().unwrap();
    assert_eq!(bound.receipt, original);
    assert_eq!(
        bound.work.dispatch.as_ref().unwrap().turn_sequence,
        setup_turn
    );

    release_writer.notify_one();
    dispatch.await.unwrap().unwrap();
    let recovering = h.stored(&agent.id).await;
    assert_eq!(recovering.conversation.active_turn, Some(setup_turn));

    // Reconnect the same conversation. The new writer can receive the owner
    // append only after recovered output settles the original setup turn.
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(h.registry.resolve(&target).is_some());
    assert_eq!(fixture.open_calls(), 1);
    let slot = AgentSlot::new(agent.id.as_str());
    let recovered = h.stored(&agent.id).await;
    assert_eq!(Harness::target(&recovered), target);
    assert_eq!(recovered.conversation.active_turn, Some(setup_turn));
    let (event, mut ack) = output(&target, 1, None);
    h.backend
        .send_agent_update(&h.runtime, &slot, event)
        .await
        .unwrap();
    assert_eq!(ack.recv().await.unwrap().cursor, 1);
    let terminal = ConversationUpdate::TurnEndedForPrompt {
        prompt_id: PromptIdentity::new(
            &target.conversation_id,
            target.runtime_generation,
            setup_turn,
        ),
        response: layer3_adapter::PromptResponse::new(layer3_adapter::TurnStopReason::EndTurn),
    };
    let (event, mut ack) = output(&target, 2, Some(terminal));
    h.backend
        .send_agent_update(&h.runtime, &slot, event)
        .await
        .unwrap();
    assert_eq!(ack.recv().await.unwrap().cursor, 2);
    owner
        .run(command_worker.run_scheduled(&setup_id))
        .await
        .unwrap()
        .unwrap();
    let completed = h.store.get_command(&setup_id).await.unwrap().unwrap();
    assert_eq!(completed.receipt, original);
    assert_eq!(completed.status, AgentResponseStatus::Completed);
    for _ in 0..2 {
        owner
            .run(command_worker.run_scheduled(&command_id))
            .await
            .unwrap()
            .unwrap();
    }
    let append = h.store.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(append.receipt, queued.receipt);
    assert_eq!(append.status, AgentResponseStatus::InProgress);
    assert_ne!(append.work.dispatch.unwrap().turn_sequence, setup_turn);
    let logs = h.store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter().filter(|log| matches!(log.kind, AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == setup_turn)).count(),
        1,
    );
    let messages: Vec<_> = logs
        .iter()
        .filter_map(|log| match &log.kind {
            AgentLogKind::OwnerMessage { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(messages, [SETUP, APPEND]);
    assert_eq!(setup_writes.load(Ordering::SeqCst), 1);
    let accepted = h.backend.prompt_acceptances();
    let [append] = accepted.as_slice() else {
        panic!(
            "expected one append through the recovered runtime, observed {}",
            accepted.len()
        );
    };
    assert_eq!(append.slot, slot);
    assert_eq!(
        append.conversation_id,
        layer3_adapter::ConversationId::new(&target.conversation_id)
    );
    assert!(matches!(append.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == APPEND));
    fixture.database.drop().await.unwrap();
}

#[derive(Default)]
struct StaleRecording {
    entered: Notify,
    release: Notify,
}

#[async_trait::async_trait]
impl AgentUpdateRecorder for StaleRecording {
    async fn record_update(
        &self,
        _: &AgentId,
        _: u64,
        _: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        _: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        assert_eq!(update.delivery_receipt().unwrap().source.cursor, 1);
        self.entered.notify_one();
        self.release.notified().await;
        Err(AgentConversationError::InvalidState("stale checkpoint"))
    }
}

fn output(
    target: &LiveAgentTarget,
    cursor: u64,
    update: Option<ConversationUpdate>,
) -> (ConversationUpdate, mpsc::Receiver<RuntimeOutputSource>) {
    let (send, acknowledgements) = mpsc::channel(1);
    (
        ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(
                RuntimeOutputSource {
                    stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
                    cursor,
                    native_conversation_id: target.conversation_id.clone(),
                    payload_sha256: format!("{cursor:064x}"),
                },
                send,
            ),
            update: update.map(|effect| RuntimeOutputUpdate::new(effect, true)),
        },
        acknowledgements,
    )
}
