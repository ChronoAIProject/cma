use super::super::cancellation_tests::submit_cancel;
use super::*;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder};
use layer3_adapter::{ContentBlock, ContentChunk, ConversationMetadata, MessageId, SessionUpdate};

const FIRST: &str = "First streamed text. ";
const NEXT: &str = "More text before Cancel. ";
const WORKING_DIRECTORY: &str = "/fixture/project";

#[derive(Clone, Copy)]
enum InterveningUpdate {
    Text,
    RuntimeMetadata,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn responses_v2_cancels_after_first_streamed_delta_and_replays_interruption() {
    with_mongo(InterveningUpdate::Text).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn responses_v2_cancel_rejects_a_non_text_advance_on_the_same_active_turn() {
    with_mongo(InterveningUpdate::RuntimeMetadata).await;
}

async fn with_mongo(update: InterveningUpdate) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("test Mongo replica URI");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_stream_cancel_{}", AgentId::generate());
    let result = std::panic::AssertUnwindSafe(exercise(&client, &name, update))
        .catch_unwind()
        .await;
    client.database(&name).drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

async fn exercise(client: &Client, name: &str, update: InterveningUpdate) {
    let store = Arc::new(MongoSandboxStore::open(client, name).await.unwrap());
    let harness = Harness::with_store(store, Arc::new(EmptyAgentSkillResolver), 1).await;
    let agent = harness.admit("streaming-response-cancel", vec![]).await;
    let agent = harness.drive_ready(&agent.id).await;
    let harness = Harness {
        updates: DurableAgentUpdateRecorder::with_incremental_output_policy(
            harness.store.clone(),
            Arc::default(),
            None,
            false,
            false,
            None,
            true,
        ),
        ..harness
    };
    let probe = runtime_tests::RuntimeProbe::interruptible();
    let (router, worker) =
        conversation_router_with_probe(&harness, Some(probe.clone()), "stream-cancel-worker").await;
    let router = authenticated(router, &harness);
    let request = Route::ResponsesV2.request(&agent.id, "Continue until interrupted.");
    let posting = router.clone();
    let pending = tokio::spawn(async move { posting.oneshot(request).await.unwrap() });
    let original = commands(&harness.store, 1).await.remove(0);
    let command_id = &original.receipt.envelope.command_id;
    let response_id = original.receipt.response_id.as_ref().unwrap();
    worker.run_one(command_id).await.unwrap();
    let response = tokio::time::timeout(Duration::from_secs(10), pending)
        .await
        .unwrap()
        .unwrap();
    receipt_headers(&response, &original);

    let active = harness.stored(&agent.id).await;
    let turn = active.conversation.active_turn.unwrap();
    let generation = active.conversation.runtime_generation.unwrap();
    let mut assembly = AgentMessageAssembly::default();
    let chunk = |text: &str| {
        ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::from(text))
                .message_id(MessageId::new(runtime_tests::REPLY_MESSAGE_ID)),
        ))
    };
    harness
        .updates
        .record_update(
            &agent.id,
            generation,
            &mut assembly,
            chunk(FIRST),
            rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    let mut body = response.into_body().into_data_stream();
    let cursor = tokio::time::timeout(Duration::from_secs(10), async {
        let mut wire = Vec::new();
        loop {
            let bytes = body
                .next()
                .await
                .expect("POST closed before first text")
                .unwrap();
            wire.extend_from_slice(&bytes);
            for event in events(std::str::from_utf8(&wire).unwrap()) {
                if event["type"] == "response.output_text.delta" {
                    assert_eq!(event["delta"], FIRST);
                    return event["sequence_number"].as_u64().unwrap();
                }
                assert!(
                    terminal(&event).is_none() && event["type"] != "error",
                    "{event}"
                );
            }
        }
    })
    .await
    .expect("an assistant delta while the turn is still active");
    drop(body);

    let controls_path = format!(
        "/api/v2/agents/{}/responses/{response_id}/controls",
        agent.id
    );
    let observed: Value = serde_json::from_str(&read(&router, &controls_path).await).unwrap();
    assert_eq!(observed["target_active"], true);
    assert_eq!(observed["target"]["response_id"], response_id.as_str());
    assert_eq!(observed["target"]["turn_sequence"], turn);
    assert_eq!(
        observed["response"]["receipt"]["command_id"],
        command_id.as_str()
    );
    assert_eq!(observed["runtime_support"]["cancel"], true);
    let revision = observed["agent_revision"].as_u64().unwrap();

    // Commit the runtime update after the HTTP observation and before Cancel.
    let runtime_update = match update {
        InterveningUpdate::Text => chunk(NEXT),
        InterveningUpdate::RuntimeMetadata => ConversationUpdate::Metadata(ConversationMetadata {
            working_directory: Some(WORKING_DIRECTORY.into()),
            ..Default::default()
        }),
    };
    harness
        .updates
        .record_update(
            &agent.id,
            generation,
            &mut assembly,
            runtime_update,
            rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    let current = harness.stored(&agent.id).await;
    assert_eq!(current.conversation.active_turn, Some(turn));
    assert_eq!(current.revision, revision + 1);
    let (status, accepted) = submit_cancel(
        &router,
        &controls_path,
        &json!({
            "turn_sequence": turn,
            "expected_agent_revision": revision,
            "command": {"type": "cancel"},
        }),
    )
    .await;
    if let InterveningUpdate::RuntimeMetadata = update {
        assert_eq!(
            current
                .conversation
                .observations
                .metadata
                .working_directory
                .as_deref(),
            Some(WORKING_DIRECTORY)
        );
        assert_eq!(status, StatusCode::CONFLICT, "{accepted}");
        assert_eq!(accepted["error"]["code"], "response_control_not_admitted");
        let command_rows = client
            .database(name)
            .collection::<mongodb::bson::Document>("agent_commands");
        assert_eq!(
            command_rows
                .count_documents(doc! { "agent_id": agent.id.as_str() })
                .await
                .unwrap(),
            1,
            "the input is the Agent's sole Command"
        );
        assert_eq!(
            harness
                .store
                .get_command(command_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            AgentResponseStatus::InProgress
        );
        assert_eq!(
            harness.stored(&agent.id).await.conversation.active_turn,
            Some(turn)
        );
        let writes = probe.inputs();
        assert_eq!(writes.len(), 1);
        assert!(matches!(
            writes[0].1,
            ConversationInput::RecoverablePrompt { .. }
        ));
        return;
    }
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["target"], observed["target"]);
    assert_eq!(accepted["expected_agent_revision"], revision);
    let control_id = AgentCommandId(
        accepted["control"]["receipt"]["command_id"]
            .as_str()
            .unwrap()
            .into(),
    );
    assert_ne!(&control_id, command_id);
    worker.run_one(&control_id).await.unwrap();
    assert_eq!(
        harness.stored(&agent.id).await.conversation.active_turn,
        Some(turn)
    );

    let replay = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v2/responses/{response_id}/events?starting_after={cursor}"
                ))
                .header("authorization", TEST_BEARER)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    receipt_headers(&replay, &original);
    probe.release_reply();
    let bytes = tokio::time::timeout(
        Duration::from_secs(10),
        to_bytes(replay.into_body(), 64 * 1024),
    )
    .await
    .expect("replay did not reach the runtime cancellation")
    .unwrap();
    let frames: Vec<_> = events(std::str::from_utf8(&bytes).unwrap()).collect();
    assert_eq!(frames[0]["type"], "response.output_text.delta");
    assert_eq!(frames[0]["delta"], NEXT);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame["sequence_number"], cursor + 1 + index as u64);
    }
    assert_eq!(
        frames.iter().filter_map(terminal).collect::<Vec<_>>(),
        ["response.incomplete"]
    );
    let final_frame = frames.last().unwrap();
    assert_eq!(final_frame["type"], "response.incomplete");
    assert_eq!(final_frame["response"]["id"], response_id.as_str());
    assert_eq!(
        final_frame["response"]["incomplete_details"]["reason"],
        "interrupted"
    );

    worker.run_one(command_id).await.unwrap();
    let command: Value =
        serde_json::from_str(&read(&router, &format!("/api/v2/commands/{command_id}")).await)
            .unwrap();
    assert_eq!(command["status"], "cancelled");
    assert_eq!(command["receipt"]["command_id"], command_id.as_str());
    assert_eq!(command["receipt"]["response_id"], response_id.as_str());
    assert_eq!(command["turn_sequence"], turn);
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation.active_turn, None);
    let writes = probe.inputs();
    assert_eq!(writes.len(), 2);
    assert!(matches!(
        writes[0].1,
        ConversationInput::RecoverablePrompt { .. }
    ));
    assert!(matches!(writes[1].1, ConversationInput::Cancel));
    assert_eq!(writes[0].0, writes[1].0);
}

fn events(wire: &str) -> impl Iterator<Item = Value> + '_ {
    wire.split_inclusive("\n\n")
        .filter(|frame| frame.ends_with("\n\n"))
        .filter_map(|frame| {
            frame
                .lines()
                .find_map(|line| line.strip_prefix("data: "))
                .map(|data| serde_json::from_str(data).expect("JSON SSE event"))
        })
}

fn terminal(event: &Value) -> Option<&str> {
    event["type"].as_str().filter(|kind| {
        matches!(
            *kind,
            "response.completed" | "response.incomplete" | "response.failed"
        )
    })
}
