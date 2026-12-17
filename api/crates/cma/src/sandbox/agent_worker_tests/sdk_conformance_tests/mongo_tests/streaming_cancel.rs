use super::super::cancellation_tests::{cancel_request, submit_cancel};
use super::*;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder};
use layer3_adapter::{ContentBlock, ContentChunk, ConversationMetadata, MessageId, SessionUpdate};

mod fixture;
use fixture::with_mongo;

mod atomicity;
mod control_pickup;
mod replacement;
use replacement::Cutoff;

const FIRST: &str = "First streamed text. ";
const NEXT: &str = "More text before Cancel. ";
const WORKING_DIRECTORY: &str = "/fixture/project";

#[derive(Clone, Copy)]
enum Scenario {
    Text,
    RuntimeMetadata,
    LostAcknowledgement,
    Replacement(Cutoff),
    ControlPickup { delayed: bool, send_next: bool },
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn responses_v2_cancels_after_first_streamed_delta_and_replays_interruption() {
    with_mongo(Scenario::Text).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn responses_v2_cancel_rejects_a_non_text_advance_on_the_same_active_turn() {
    with_mongo(Scenario::RuntimeMetadata).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn responses_v2_recovers_lost_cancel_receipt_after_the_turn_closes() {
    with_mongo(Scenario::LostAcknowledgement).await;
}

async fn exercise(
    harness: Harness<MongoSandboxStore>,
    client: &Client,
    name: &str,
    agent: Agent,
    scenario: Scenario,
    coordinator: Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
) {
    if matches!(
        scenario,
        Scenario::Replacement(_)
            | Scenario::ControlPickup {
                send_next: true,
                ..
            }
    ) {
        crate::store::agent_log_segments::startup_failure::tests::configure_funding(
            &client.database(name),
            &agent.owner,
        )
        .await;
    }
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
    let wake = Arc::new(tokio::sync::Notify::new());
    // A paired request on a peer has no process-local wake at the owning scheduler.
    let admission_wake = matches!(
        scenario,
        Scenario::ControlPickup {
            send_next: false,
            ..
        }
    )
    .then(|| wake.clone());
    let (services, context) = projection_components(&harness, Some(probe.clone())).await;
    let (router, worker) = v2_tests::compose_with_authority(
        &harness,
        services,
        context,
        "stream-cancel-worker",
        Arc::new(v2_tests::Authority(harness.workspace.owner.clone())),
        None,
        admission_wake,
    );
    let router = authenticated(router, &harness);
    let request = Route::ResponsesV2.request(&agent.id, "Continue until interrupted.");
    let posting = router.clone();
    let authority = layer2_core::agent_ownership::execution_authority().unwrap();
    let pending = tokio::spawn(async move {
        authority
            .run(posting.oneshot(request))
            .await
            .unwrap()
            .unwrap()
    });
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
            &chunk(FIRST),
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

    if let Scenario::ControlPickup { delayed, send_next } = scenario {
        control_pickup::exercise(
            &harness,
            &router,
            worker.with_ownership(Some(coordinator.clone())),
            coordinator,
            &original,
            &active,
            &controls_path,
            revision,
            probe,
            wake,
            delayed,
            send_next,
        )
        .await;
        return;
    }

    if let Scenario::Replacement(mode) = scenario {
        let db = client.database(name);
        let (control, replacement) =
            replacement::submit(&router, &agent.id, response_id, turn, revision, mode).await;
        worker.run_one(&control).await.unwrap();
        let dispatched = harness.store.get_command(&control).await.unwrap().unwrap();
        let dispatch = dispatched
            .work
            .dispatch
            .as_ref()
            .expect("interrupt dispatched");
        assert_eq!(dispatch.turn_sequence, turn);
        assert_eq!(
            harness.stored(&agent.id).await.conversation.active_turn,
            Some(turn)
        );

        replacement::mark(&db, &dispatched, mode).await;
        let before = atomicity::snapshot(&db).await;
        let successor = if matches!(mode, Cutoff::Successor | Cutoff::FinishedSuccessor) {
            Some(replacement::install_successor(&db, &dispatched).await)
        } else {
            None
        };
        if matches!(mode, Cutoff::Abort | Cutoff::LostAck) || mode.finished() {
            atomicity::record(
                &db,
                &harness,
                &mut assembly,
                &agent.id,
                generation,
                mode,
                &before,
            )
            .await;
            if mode.finished() {
                replacement::assert_finished(
                    &db,
                    &harness.store,
                    &dispatched,
                    &replacement,
                    successor,
                )
                .await;
                worker.run_one(command_id).await.unwrap();
                assert_eq!(
                    harness
                        .store
                        .get_command(command_id)
                        .await
                        .unwrap()
                        .unwrap()
                        .status,
                    AgentResponseStatus::Completed
                );
                return;
            }
        } else {
            probe.release_reply();
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let current = harness.stored(&agent.id).await;
                if current.status == AgentStatus::Ready
                    && current.conversation.active_turn.is_none()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("recorder publishes Ready for the cancelled turn");

        let at_publication = harness.store.get_command(&control).await.unwrap().unwrap();
        let original_at_publication = harness
            .store
            .get_command(&original.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        if matches!(mode, Cutoff::Parked) {
            let after = atomicity::snapshot(&db).await;
            assert_eq!(
                after["agent_commands"], before["agent_commands"],
                "old parked receipts retain their original state"
            );
            assert_eq!(
                after["agent_command_orders"],
                before["agent_command_orders"]
            );
            return;
        }
        if at_publication.status != AgentResponseStatus::Completed {
            worker.run_one(&control).await.unwrap();
        }
        let settled = harness.store.get_command(&control).await.unwrap().unwrap();
        if let Some(successor) = successor {
            assert_eq!(replacement::lease(&db, &agent.id).await, Some(successor));
        } else {
            replacement::assert_claimable(&db, &harness.store, &settled, &replacement).await;
        }
        atomicity::assert_settled(&db, &before, &dispatched, &original).await;
        assert_eq!(
            at_publication.status,
            AgentResponseStatus::Completed,
            "the recorder must settle the targeted control with its cancelled cutoff"
        );
        assert_eq!(
            original_at_publication.status,
            AgentResponseStatus::Cancelled
        );
        worker.run_one(&control).await.unwrap();
        assert_eq!(
            harness.store.get_command(&control).await.unwrap().unwrap(),
            at_publication,
            "reconciliation must preserve the cutoff receipt"
        );
        return;
    }

    // Commit the runtime update after the HTTP observation and before Cancel.
    let runtime_update = match scenario {
        Scenario::Text | Scenario::LostAcknowledgement | Scenario::Replacement(_) => chunk(NEXT),
        Scenario::ControlPickup { .. } => unreachable!("handled above"),
        Scenario::RuntimeMetadata => ConversationUpdate::Metadata(ConversationMetadata {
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
            &runtime_update,
            rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    let current = harness.stored(&agent.id).await;
    assert_eq!(current.conversation.active_turn, Some(turn));
    assert_eq!(current.revision, revision + 1);
    let intent = json!({
        "turn_sequence": turn,
        "expected_agent_revision": revision,
        "command": {"type": "cancel"},
    });
    let (control_id, lost_receipt) = if let Scenario::LostAcknowledgement = scenario {
        let acknowledgement = router
            .clone()
            .oneshot(cancel_request(&controls_path, &intent))
            .await
            .unwrap();
        assert_eq!(acknowledgement.status(), StatusCode::ACCEPTED);
        // The server admitted the request. Discard its reply before reading the receipt.
        drop(acknowledgement);
        let mut admitted = commands(&harness.store, 2).await;
        assert_eq!(&admitted[0].receipt.envelope.command_id, command_id);
        let cancellation = admitted.pop().unwrap();
        assert_eq!(
            cancellation.receipt.envelope.command,
            AgentCommand::Interrupt
        );
        assert_eq!(cancellation.status, AgentResponseStatus::Queued);
        (
            cancellation.receipt.envelope.command_id.clone(),
            Some(cancellation.receipt),
        )
    } else {
        let (status, submitted) = submit_cancel(&router, &controls_path, &intent).await;
        if let Scenario::RuntimeMetadata = scenario {
            assert_eq!(
                current
                    .conversation
                    .observations
                    .metadata
                    .working_directory
                    .as_deref(),
                Some(WORKING_DIRECTORY)
            );
            assert_eq!(status, StatusCode::CONFLICT, "{submitted}");
            assert_eq!(submitted["error"]["code"], "response_control_not_admitted");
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
        assert_eq!(status, StatusCode::ACCEPTED, "{submitted}");
        assert_eq!(submitted["target"], observed["target"]);
        assert_eq!(submitted["expected_agent_revision"], revision);
        let id = submitted["control"]["receipt"]["command_id"]
            .as_str()
            .unwrap();
        (AgentCommandId(id.into()), None)
    };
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
    if let Some(original_control) = lost_receipt {
        let lookup = format!("{controls_path}/lookup");
        let (status, recovered) = submit_cancel(&router, &lookup, &intent).await;
        assert_eq!(status, StatusCode::OK, "{recovered}");
        assert_eq!(recovered["state"], "admitted");
        let control = &recovered["control"];
        assert_eq!(control["target"], observed["target"]);
        assert_eq!(control["expected_agent_revision"], revision);
        assert_eq!(control["control"]["status"], "completed");
        assert_eq!(
            control["control"]["receipt"],
            json!({
                "command_id": original_control.envelope.command_id,
                "agent_id": original_control.envelope.agent_id,
                "response_id": original_control.response_id,
                "admitted_at": original_control.admitted_at,
                "agent_order": original_control.agent_order,
                "event_cursor": original_control.event_cursor,
            })
        );
        worker.run_one(&control_id).await.unwrap();
        assert_eq!(
            client
                .database(name)
                .collection::<mongodb::bson::Document>("agent_commands")
                .count_documents(doc! { "agent_id": agent.id.as_str() })
                .await
                .unwrap(),
            2,
            "receipt recovery retains only the input and the original Cancel"
        );
    }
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
