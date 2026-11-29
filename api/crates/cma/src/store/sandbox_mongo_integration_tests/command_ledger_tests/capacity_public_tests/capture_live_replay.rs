use super::*;
use axum::{http::Method, Router};
use layer2_core::sandbox::store::AgentResponseCapture;
use serde_json::{json, Value};

struct ReplayCapture {
    gate: CaptureBarrier,
    allow_advance: bool,
}

#[async_trait::async_trait]
impl AgentResponseLogStore for ReplayCapture {
    async fn agent_output_reader(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + '_>>, SandboxStoreError> {
        self.gate.agent_output_reader(agent, turn).await
    }

    async fn agent_output_capture(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + '_>>>, SandboxStoreError>
    {
        if self.allow_advance && self.gate.indexed {
            self.gate.pause(agent).await;
            self.gate.store.agent_output_capture(agent, turn).await
        } else {
            Ok(self
                .agent_output_reader(agent, turn)
                .await?
                .map(AgentResponseCapture::exact))
        }
    }

    async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        self.gate.agent_response_log_window(agent, turn).await
    }
    async fn agent_response_log_capture(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        if self.allow_advance && !self.gate.indexed {
            self.gate.pause(agent).await;
            self.gate
                .store
                .agent_response_log_capture(agent, turn)
                .await
        } else {
            Ok(AgentResponseCapture::exact(
                self.agent_response_log_window(agent, turn).await?,
            ))
        }
    }
}

fn router(
    store: Arc<MongoSandboxStore>,
    authority: Arc<Authority>,
    source: Arc<ReplayCapture>,
) -> Router {
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let commands = AgentCommandService::new(store.clone(), access.clone(), authority);
    let reads = AgentReadService::new(store, Arc::new(NoResources))
        .with_resource_access(access)
        .with_response_logs(Some(source));
    layer1_public::responses::v2::router(
        layer1_public::responses::v2::ResponsesV2State::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            commands,
            reads,
        )
        .with_paged_events(true),
    )
}

const REPLAY_REQUEST_ID: &str = "a37c4000-9000-4000-8000-000000000001";

#[derive(Clone, Default)]
struct Trace(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Trace {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn live_replay_after_two_consecutive_writer_commits() {
    let trace = Trace::default();
    let output = trace.clone();
    let _logs = tracing::subscriber::set_default(
        tracing_subscriber::fmt().json().without_time()
            .with_env_filter("layer1_public::responses::v2::read_cycle=debug,cma::store::segment_response::advance=debug")
            .with_writer(move || output.clone())
            .finish(),
    );
    for indexed in [true, false] {
        for (writer_on, allow_advance) in [(true, false), (true, true), (false, true)] {
            trace.0.lock().unwrap().clear();
            tokio::time::timeout(
                Duration::from_secs(30),
                replay(indexed, writer_on, allow_advance, 0),
            )
            .await
            .expect("live replay did not settle");
            let logs = trace.0.lock().unwrap();
            let rows: Vec<Value> = std::str::from_utf8(&logs)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let failures: Vec<_> = rows
                .iter()
                .map(|row| &row["fields"])
                .filter(|fields| {
                    fields["message"] == "Responses v2 observation failure"
                        && fields["request_id"] == REPLAY_REQUEST_ID
                })
                .collect();
            if allow_advance {
                assert!(failures.is_empty(), "{failures:?}");
            } else {
                assert_eq!(failures.len(), 2, "{failures:?}");
                for (fields, disposition) in failures.iter().zip(["first", "closing"]) {
                    assert_eq!(fields["method"], "GET");
                    assert_eq!(fields["initial_after"], 1);
                    assert_eq!(fields["next"], 2);
                    assert_eq!(fields["stage"], "capture_open");
                    assert_eq!(fields["category"], "capture_advanced");
                    assert_eq!(fields["disposition"], disposition);
                }
                assert_eq!(failures[0]["recovery"], "recapture");
                assert!(failures[1]["recovery"].is_null());
            }
        }
    }
    tokio::time::timeout(Duration::from_secs(90), replay(false, true, true, 201))
        .await
        .expect("legacy compatibility replay did not settle");
}

async fn replay(indexed: bool, writer_on: bool, allow_advance: bool, warmup_chunks: usize) {
    let (client, name) = database("live_indexed_replay").await;
    let (store, agent, _, execution, authority, sends) = composed_with_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        Some((100, true)),
    )
    .await;
    let connection = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut opened_readers = Vec::new();
    for _ in 0..2 {
        let client = Client::with_uri_str(&connection).await.unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .with_fleet_log_percentage(100)
                .with_bounded_response_reads(true),
        );
        let source = Arc::new(ReplayCapture {
            gate: CaptureBarrier {
                store: store.clone(),
                indexed,
                gate: Mutex::new(None),
            },
            allow_advance,
        });
        opened_readers.push((router(store, authority.clone(), source.clone()), source));
    }
    let (reader, source) = opened_readers.pop().unwrap();
    let (submitter, _) = opened_readers.pop().unwrap();
    let post = submitter
        .oneshot(request(
            &agent,
            Method::POST,
            "/api/v2/responses",
            Some(json!({"conversation":agent.id, "input":"question", "stream":true})),
        ))
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::OK);
    let response_id = post.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let command_id = AgentCommandId(post.headers()["x-cma-command-id"].to_str().unwrap().into());
    let writer_client = Client::with_uri_str(&connection).await.unwrap();
    let writer = Arc::new(
        MongoSandboxStore::open(&writer_client, &name)
            .await
            .unwrap()
            .prepare_bounded_admission(std::slice::from_ref(&agent.id))
            .await
            .unwrap(),
    );
    AgentCommandWorker::new(store.clone(), execution, "live-replay-worker".into())
        .unwrap()
        .run_one(&command_id)
        .await
        .unwrap();
    if indexed {
        let active = store.get_agent(&agent.id).await.unwrap().unwrap();
        super::super::super::runtime_loss_budget::adopt(
            &store,
            &active,
            AgentLogKind::ModeChanged {
                mode: "fixture-mode".into(),
            },
        )
        .await;
    }
    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        writer.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        writer_on,
    );
    let mut assembly = AgentMessageAssembly::default();

    let mut opening = post.into_body().into_data_stream();
    for expected in [0, 1] {
        assert_eq!(
            frame(&opening.next().await.unwrap().unwrap()).unwrap().0,
            expected
        );
    }
    drop(opening);
    let active = writer.get_agent(&agent.id).await.unwrap().unwrap();
    let generation = active.conversation.runtime_generation.unwrap();
    for _ in 0..warmup_chunks {
        append(&recorder, &agent, generation, &mut assembly, "x").await;
    }
    let expected = format!("{}part A part B", "x".repeat(warmup_chunks));

    let path = format!("/api/v2/responses/{response_id}/events?starting_after=1");
    let mut get = request(&agent, Method::GET, &path, None);
    get.headers_mut()
        .insert("x-request-id", REPLAY_REQUEST_ID.parse().unwrap());
    let response = reader.clone().oneshot(get).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-cma-response-id"], response_id);
    assert_eq!(response.headers()["x-cma-command-id"], command_id.as_str());
    let mut body = response.into_body().into_data_stream();
    let (captured, resume) = source.gate.arm().await;
    let (frames, mut observed) = tokio::sync::mpsc::unbounded_channel();
    let reading = tokio::spawn(async move {
        while let Some(bytes) = body.next().await {
            frames.send(bytes.unwrap()).unwrap();
        }
    });
    let before = captured.await.unwrap();
    let turn = before.conversation.active_turn.unwrap();
    let generation = before.conversation.runtime_generation.unwrap();
    append(&recorder, &agent, generation, &mut assembly, "part A").await;
    if writer_on {
        let after_a = assert_advanced(&before, &writer, turn, "part A").await;
        if warmup_chunks > 0 {
            let capture = source
                .gate
                .store
                .agent_response_log_capture(&before, Some(turn))
                .await
                .unwrap();
            assert!(capture.source.is_none());
            assert_eq!(capture.advanced, Some(after_a));
        }
        let (captured, release_second) = source.gate.arm().await;
        resume.send(()).unwrap();
        let second = captured.await.unwrap();
        append(&recorder, &agent, generation, &mut assembly, " part B").await;
        assert_advanced(&second, &writer, turn, " part B").await;
        release_second.send(()).unwrap();
    } else {
        let after_a = writer.get_agent(&agent.id).await.unwrap().unwrap();
        append(&recorder, &agent, generation, &mut assembly, " part B").await;
        let after = writer.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(after.conversation.last_seq, after_a.conversation.last_seq);
        let quiet = writer
            .agent_log(&agent.id, before.conversation.last_seq, 32)
            .await
            .unwrap();
        assert!(quiet
            .iter()
            .all(|entry| !matches!(entry.kind, AgentLogKind::AgentMessageDelta { .. })));
        resume.send(()).unwrap();
        complete(&recorder, &before, &mut assembly).await;
    }

    let first = observed.recv().await.unwrap();
    let mut values = Vec::new();
    if allow_advance {
        let (sequence, value) = frame(&first).unwrap();
        assert_eq!(sequence, 2);
        values.push(value);
        if writer_on {
            let active = writer.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(active.conversation.active_turn, Some(turn));
        }
    } else {
        let wire = std::str::from_utf8(&first).unwrap();
        let error: Value = serde_json::from_str(
            wire.lines()
                .find_map(|line| line.strip_prefix("data: "))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(error["code"], "response_observation_unavailable");
        assert_eq!(error["sequence_number"], 2);
        assert!(!wire.lines().any(|line| line.starts_with("id:")));
        assert!(observed.recv().await.is_none());
    }
    if writer_on {
        complete(&recorder, &before, &mut assembly).await;
    }
    while let Some(bytes) = observed.recv().await {
        values.extend(frame(&bytes).map(|(_, value)| value));
    }
    reading.await.unwrap();
    if allow_advance {
        assert_complete(&values, &expected);
    }

    let replay = reader
        .oneshot(request(&agent, Method::GET, &path, None))
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::OK);
    let mut replay = replay.into_body().into_data_stream();
    let mut retained = Vec::new();
    while let Some(bytes) = replay.next().await {
        retained.extend(frame(&bytes.unwrap()).map(|(_, frame)| frame));
    }
    assert_complete(&retained, &expected);
    if allow_advance {
        assert_eq!(values, retained);
    }
    let durable = writer
        .agent_log(&agent.id, before.conversation.last_seq, 32)
        .await
        .unwrap();
    let final_messages: Vec<_> = durable
        .iter()
        .filter_map(|row| match &row.kind {
            AgentLogKind::AgentMessage { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(final_messages, [expected.as_str()]);
    assert_eq!(
        durable
            .iter()
            .filter(|row| matches!(row.kind, AgentLogKind::TurnCompleted { .. }))
            .count(),
        1
    );
    let after = writer.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(after.status, AgentStatus::Ready);
    assert_eq!(after.conversation.active_turn, None);
    assert_eq!(sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    eprintln!(
        "indexed={indexed} writer_on={writer_on} live_capture={allow_advance} warmup_chunks={warmup_chunks} retained_frames={}",
        retained.len()
    );
    client.database(&name).drop().await.unwrap();
}

async fn append(
    recorder: &DurableAgentUpdateRecorder,
    agent: &Agent,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    text: &'static str,
) {
    recorder
        .record_update(
            &agent.id,
            generation,
            assembly,
            ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::from(text)).message_id(MessageId::new("reply")),
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
}

async fn assert_advanced(
    before: &Agent,
    writer: &MongoSandboxStore,
    turn: u64,
    text: &str,
) -> Agent {
    let after = writer.get_agent(&before.id).await.unwrap().unwrap();
    let rows = writer
        .agent_log(&before.id, before.conversation.last_seq, 32)
        .await
        .unwrap();
    let mut deltas = rows.iter().filter_map(|row| match &row.kind {
        AgentLogKind::AgentMessageDelta { content, .. } => Some(content.as_str()),
        _ => None,
    });
    assert_eq!(deltas.next(), Some(text));
    assert_eq!(deltas.next(), None);
    assert!(
        before.proves_output_advance(&after, turn, &rows),
        "{rows:?}"
    );
    after
}

async fn complete(
    recorder: &DurableAgentUpdateRecorder,
    agent: &Agent,
    assembly: &mut AgentMessageAssembly,
) {
    let native = agent.conversation.conversation_id.as_deref().unwrap();
    let generation = agent.conversation.runtime_generation.unwrap();
    let turn = agent.conversation.active_turn.unwrap();
    let (acks, mut received) = tokio::sync::mpsc::channel(1);
    recorder
        .record_update(
            &agent.id,
            generation,
            assembly,
            ConversationUpdate::RuntimeOutput {
                receipt: RuntimeOutputReceipt::new(
                    RuntimeOutputSource {
                        stream_id: uuid::Uuid::new_v4().to_string(),
                        cursor: 1,
                        native_conversation_id: native.into(),
                        payload_sha256: "a".repeat(64),
                    },
                    acks,
                ),
                update: Some(
                    Box::new(ConversationUpdate::TurnEndedForPrompt {
                        prompt_id: PromptIdentity::new(native, generation, turn),
                        response: PromptResponse::new(TurnStopReason::EndTurn),
                    })
                    .into(),
                ),
            },
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert!(received.recv().await.is_some());
}

fn assert_complete(frames: &[Value], expected: &str) {
    assert!(frames
        .iter()
        .enumerate()
        .all(|(index, event)| event["sequence_number"] == index + 2));
    let text: String = frames
        .iter()
        .filter(|event| event["type"] == "response.output_text.delta")
        .map(|event| event["delta"].as_str().unwrap())
        .collect();
    assert_eq!(text, expected);
    assert_eq!(
        frames
            .iter()
            .filter(|event| event["type"] == "response.output_text.done")
            .count(),
        1
    );
    assert_eq!(
        frames
            .iter()
            .filter(|event| event["type"] == "response.completed")
            .count(),
        1
    );
    assert_eq!(frames.last().unwrap()["type"], "response.completed");
}
