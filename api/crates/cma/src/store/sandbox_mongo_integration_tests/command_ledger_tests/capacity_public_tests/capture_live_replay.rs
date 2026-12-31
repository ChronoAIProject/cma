use layer2_core::sandbox::AgentOutputCapture as _;
use super::*;
use axum::{http::Method, Router};
use layer1_public::responses::v2::ReplayReadFailure;
use serde_json::{json, Value};
use std::sync::Mutex as TraceMutex;

#[path = "capture_live_replay_fixture.rs"]
mod fixture;
use fixture::ReplayFixture;

#[path = "capture_live_replay_sdk.rs"]
mod sdk;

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

    async fn agent_bound_output_capture(
        &self,
        agent: &Agent,
        binding: &layer2_core::sandbox::agent_io::CommandOutputBinding,
        live: bool,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + '_>>>, SandboxStoreError>
    {
        if self.gate.indexed {
            self.gate.pause(agent).await;
        }
        self.gate
            .store
            .agent_bound_output_capture(agent, binding, live && self.allow_advance)
            .await
    }

    async fn agent_bound_response_window(
        &self,
        agent: &Agent,
        binding: &layer2_core::sandbox::agent_io::CommandOutputBinding,
        live: bool,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        if !self.gate.indexed {
            self.gate.pause(agent).await;
        }
        self.gate
            .store
            .agent_bound_response_window(agent, binding, live && self.allow_advance)
            .await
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
    failures: Arc<TraceMutex<Vec<ReplayReadFailure>>>,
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
        .with_paged_events(true)
        .with_replay_read_failures(failures),
    )
}

const REPLAY_REQUEST_ID: &str = "a37c4000-9000-4000-8000-000000000001";

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn live_replay_after_two_consecutive_writer_commits() {
    for indexed in [true, false] {
        for (writer_on, allow_advance) in [(true, false), (true, true), (false, true)] {
            tokio::time::timeout(
                Duration::from_secs(30),
                replay(indexed, writer_on, allow_advance, 0),
            )
            .await
            .expect("live replay did not settle");
        }
    }
    tokio::time::timeout(Duration::from_secs(90), replay(false, true, true, 201))
        .await
        .expect("legacy compatibility replay did not settle");
}

async fn replay(indexed: bool, writer_on: bool, allow_advance: bool, warmup_chunks: usize) {
    let fixture = ReplayFixture::open(indexed, allow_advance).await;
    let agent = &fixture.agent;
    let source = &fixture.source;
    let reader = &fixture.reader;
    let post = fixture
        .submitter
        .clone()
        .oneshot(request(
            agent,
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
    let writer = fixture.dispatch(&command_id).await;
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
        append(&recorder, agent, generation, &mut assembly, "x").await;
    }
    let burst = if writer_on && allow_advance && warmup_chunks == 0 {
        layer2_core::sandbox::store::indexed::OUTPUT_PAGE_POINTS
    } else {
        0
    };
    let expected = format!(
        "{}part A{} part B",
        "x".repeat(warmup_chunks),
        "y".repeat(burst)
    );

    let path = format!("/api/v2/responses/{response_id}/events?starting_after=1");
    let mut get = request(agent, Method::GET, &path, None);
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
    append(&recorder, agent, generation, &mut assembly, "part A").await;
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
        // Keep the first read suspended until the append crosses a proof page.
        for _ in 0..burst {
            append(&recorder, agent, generation, &mut assembly, "y").await;
        }
        let (captured, release_second) = source.gate.arm().await;
        resume.send(()).unwrap();
        let second = captured.await.unwrap();
        append(&recorder, agent, generation, &mut assembly, " part B").await;
        assert_advanced(&second, &writer, turn, " part B").await;
        release_second.send(()).unwrap();
    } else {
        let after_a = writer.get_agent(&agent.id).await.unwrap().unwrap();
        append(&recorder, agent, generation, &mut assembly, " part B").await;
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
    let observed = std::mem::take(&mut *fixture.failures.lock().unwrap());
    if allow_advance {
        assert!(observed.is_empty(), "{observed:?}");
    } else {
        assert_eq!(
            observed,
            [true, false].map(|retry| ReplayReadFailure {
                request_id: Some(REPLAY_REQUEST_ID.to_owned()),
                starting_after: 1,
                next: 2,
                stage: "capture_open",
                category: "capture_advanced",
                retry,
            })
        );
    }
    if allow_advance {
        assert_complete(&values, &expected);
    }

    let replay = reader
        .clone()
        .oneshot(request(agent, Method::GET, &path, None))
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
    fixture.assert_settled(&writer, &before, &expected).await;
    eprintln!(
        "indexed={indexed} writer_on={writer_on} live_capture={allow_advance} warmup_chunks={warmup_chunks} retained_frames={}",
        retained.len()
    );
    fixture.client.database(&fixture.name).drop().await.unwrap();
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
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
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
    let (acks, _received) = tokio::sync::mpsc::channel(1);
    recorder
        .record_update(
            &agent.id,
            generation,
            assembly,
            &ConversationUpdate::RuntimeOutput {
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
