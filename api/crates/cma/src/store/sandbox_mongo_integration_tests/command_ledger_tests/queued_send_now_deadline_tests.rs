use super::super::super::super::execution_tests::{
    fixture_command_execution, fixture_interruptible_command_execution, prepare_log_fixture,
};
use super::super::super::super::worker_permit_tests;
use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder};
use layer3_adapter::{
    ContentBlock, ContentChunk, ConversationInput, ConversationInputSender, ConversationUpdate,
    MessageId, SessionUpdate,
};
use std::time::{Duration, UNIX_EPOCH};

async fn promote(
    store: &Arc<MongoSandboxStore>,
    agent: &Agent,
    control: &TargetedControlReservation,
) -> (
    ControlPost,
    AdmittedAgentCommand,
    AgentCommandId,
    AgentCommandId,
) {
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut request = live_request(agent, &parent, "followup");
    request.queue_deadline = shift(&request.admitted_at, 1800);
    let original = record(store.reserve_command(request).await.unwrap());
    let post = ControlPost::send_now(store, agent, &control.target, &source_of(&original)).await;
    let (status, _, body) = post.send().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let control_id =
        serde_json::from_value(body["control"]["receipt"]["command_id"].clone()).unwrap();
    let successor_id =
        serde_json::from_value(body["response"]["receipt"]["command_id"].clone()).unwrap();
    let successor = retained(store, &successor_id).await;
    assert_eq!(successor.queue_deadline, original.queue_deadline);
    let stopped = retained(store, &control_id).await;
    assert_eq!(
        stopped.queue_deadline,
        shift(&stopped.receipt.admitted_at, 5)
    );
    let consumed = retained(store, &original.receipt.envelope.command_id).await;
    assert_eq!(consumed.receipt, original.receipt);
    assert_eq!(consumed.status, AgentResponseStatus::Cancelled);
    assert!(consumed.work.dispatch.is_none());
    (post, original, control_id, successor_id)
}

fn shift(at: &str, seconds: i64) -> String {
    let seconds = layer2_core::seconds_from_rfc3339(at)
        .unwrap()
        .checked_add_signed(seconds)
        .unwrap();
    layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds))
}

async fn retained(store: &MongoSandboxStore, id: &AgentCommandId) -> AdmittedAgentCommand {
    store.get_command(id).await.unwrap().unwrap()
}

async fn age_successor(store: &MongoSandboxStore, successor_id: &AgentCommandId) {
    let successor = retained(store, successor_id).await;
    let admitted = shift(&successor.receipt.admitted_at, -310);
    let deadline = shift(&successor.queue_deadline, -310);
    let update = store
        .agent_commands
        .update_one(
            doc! { "_id": successor_id.as_str(), "revision": i64::try_from(successor.revision).unwrap() },
            doc! { "$set": {
                "record.receipt.admitted_at": &admitted,
                "record.queue_deadline": &deadline,
                "queue_deadline": &deadline,
            }},
        )
        .await
        .unwrap();
    assert_eq!(update.modified_count, 1);
    assert!(shift(&admitted, 300) < layer2_core::now_rfc3339());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn delayed_stop_publication_allows_one_successor_dispatch() {
    let (client, name) = database("promoted_stop_delivery").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let (store, agent) = prepare_log_fixture(store, agent, 6).await;
    let (store, agent, target, active) = compose_active(store, agent, parent).await;
    DurableAgentUpdateRecorder::new(Arc::new(store.clone()))
        .record_update(
            &agent.id,
            agent.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::from("Answer"))
                    .message_id(MessageId::new("answer")),
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let (store, ownership) = worker_permit_tests::register(store, &client.database(&name)).await;
    let authority = ownership.acquire(&agent.id).await.unwrap().unwrap();
    let store = Arc::new(store);
    let (_, original, control_id, successor_id) = promote(&store, &agent, &target).await;

    let (execution, stops) = fixture_interruptible_command_execution(
        &store,
        &agent,
        ConversationInputSender::spawn(1, |input| async move {
            assert!(matches!(input, ConversationInput::Cancel));
            Ok(())
        }),
    );
    let stop_worker = AgentCommandWorker::new(store.clone(), execution, "stop".into())
        .unwrap()
        .with_ownership(Some(ownership.clone()));
    stop_worker.run_scheduled(&control_id).await.unwrap();
    assert_eq!(stops.load(std::sync::atomic::Ordering::SeqCst), 1);

    age_successor(&store, &successor_id).await;
    let (execution, sends) = fixture_command_execution(&store, &agent);
    let worker = AgentCommandWorker::new(store.clone(), execution, "successor".into())
        .unwrap()
        .with_ownership(Some(ownership));
    worker.run_scheduled(&successor_id).await.unwrap();
    assert_eq!(
        retained(&store, &successor_id).await.status,
        AgentResponseStatus::Queued
    );
    assert_eq!(sends.load(std::sync::atomic::Ordering::SeqCst), 0);

    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    authority
        .run(finish(&store, &current, &active))
        .await
        .unwrap();
    assert_eq!(
        retained(&store, &control_id).await.status,
        AgentResponseStatus::Completed
    );
    for _ in 0..2 {
        worker.run_scheduled(&successor_id).await.unwrap();
    }
    let dispatched = retained(&store, &successor_id).await;
    assert!(dispatched.work.dispatch.is_some());
    assert_eq!(sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    let consumed = retained(&store, &original.receipt.envelope.command_id).await;
    assert_eq!(consumed.status, AgentResponseStatus::Cancelled);
    assert!(consumed.work.dispatch.is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failed_stop_leaves_the_successor_queued_until_its_deadline() {
    let (client, name) = database("promoted_stop_failure").await;
    let (store, agent, target, _) = composed(&name, &client).await;
    let store = Arc::new(store);
    let (post, _, control_id, successor_id) = promote(&store, &agent, &target).await;
    let control = retained(&store, &control_id).await;
    store
        .reject_unclaimed_command(
            &control_id,
            control.revision,
            CommandFailureCode::ExecutionFailed,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let (status, _, queued) = post.send().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{queued}");
    assert_eq!(queued["control"]["status"], "failed");
    assert_eq!(queued["response"]["status"], "queued");

    let successor = retained(&store, &successor_id).await;
    assert!(successor.work.dispatch.is_none());
    assert_eq!(
        store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .active_turn,
        Some(target.target.turn_sequence)
    );
    store
        .reject_unclaimed_command(
            &successor_id,
            successor.revision,
            CommandFailureCode::QueueTimeout,
            successor.queue_deadline.clone(),
        )
        .await
        .unwrap();
    let (status, _, expired) = post.send().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{expired}");
    assert_eq!(expired["control"]["receipt"], queued["control"]["receipt"]);
    assert_eq!(
        expired["response"]["receipt"],
        queued["response"]["receipt"]
    );
    assert_eq!(expired["response"]["status"], "failed");
    assert_eq!(
        retained(&store, &successor_id)
            .await
            .work
            .failure
            .unwrap()
            .code,
        CommandFailureCode::QueueTimeout
    );
    assert!(store
        .list_queued_inputs(&agent.id)
        .await
        .unwrap()
        .is_empty());
    client.database(&name).drop().await.unwrap();
}
