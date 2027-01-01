use super::*;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::store::AgentLogStore;

struct Legacy {
    indexed: Arc<Source>,
    bounded: bool,
    switch: AtomicBool,
}
#[async_trait]
impl AgentResponseLogStore for Legacy {
    async fn agent_output_reader(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + '_>>, SandboxStoreError> {
        if self.switch.load(Ordering::SeqCst) {
            self.indexed.agent_output_reader(agent, turn).await
        } else {
            Ok(None)
        }
    }
    async fn agent_bound_response_window(
        &self,
        agent: &Agent,
        binding: &layer2_core::sandbox::agent_io::CommandOutputBinding,
        _: bool,
    ) -> Result<
        layer2_core::sandbox::store::AgentResponseCapture<Option<AgentResponseLogWindow>>,
        SandboxStoreError,
    > {
        let rows = &self.indexed.data.rows;
        binding.verify(
            rows.get(&binding.operation_sequence),
            rows.get(&binding.turn_sequence),
        )?;
        Ok(layer2_core::sandbox::store::AgentResponseCapture::exact(
            self.agent_response_log_window(agent, Some(binding.turn_sequence))
                .await?,
        ))
    }

    async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        Ok(self.bounded.then(|| AgentResponseLogWindow {
            through: agent.conversation.last_seq,
            turn_sequence: turn,
            entries: self
                .indexed
                .data
                .rows
                .range(turn.unwrap()..)
                .map(|(_, row)| row.clone())
                .collect(),
        }))
    }
}

async fn state(f: &IndexedFixture) -> (crate::responses::v2::ResponsesV2State, CommandReceiptView) {
    for row in f.source.data.rows.values() {
        f.store
            .append_agent_log(&f.agent.id, row.appended_at.clone(), row.kind.clone())
            .await
            .unwrap();
    }
    let commands = AgentCommandService::new(
        Arc::new(BoundCommands(f.store.clone())),
        f.access.clone(),
        Arc::new(Authority),
    );
    let state = crate::responses::v2::ResponsesV2State::new(
        f.state.agent_page_origin.clone(),
        commands,
        f.reads.clone(),
    );
    let router = crate::responses::v2::router(state.clone());
    let response = router
        .oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("combined-http"),
            Some(json!({"conversation":"agt_indexed","input":"Hello","stream":true,"metadata":{"fixture":"fixture metadata"}})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    let record = f
        .store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .remove(0);
    let held = f
        .reads
        .authorize_event_stream(&context("owner-a"), None, &f.agent.id)
        .await
        .unwrap();
    let reading = state
        .commands
        .response_for_stream(&held, record.receipt.response_id.as_ref().unwrap())
        .await
        .unwrap();
    (state, reading.command.receipt)
}

#[tokio::test]
async fn personal_durable_stream_uses_one_authority_read_per_buffered_frame() {
    use crate::responses::v2::{read_cycle::ObservationFailures, stream_pages};
    use futures_util::StreamExt;
    use layer2_core::sandbox::agent_observation::durable_read_scope;

    let mut kinds = beginning();
    kinds.extend([
        message("answer"),
        AgentLogKind::TurnCompleted { turn_sequence: 4 },
    ]);
    let f = make_bound(kinds).await;
    let (state, receipt) = state(&f).await;
    let (reads, access, held) = authorize(&f, false).await;
    let commands = AgentCommandService::new(
        Arc::new(BoundCommands(f.store.clone())),
        Arc::new(ResourceAccessService::new(
            access.clone(),
            Arc::new(Authority),
        )),
        Arc::new(Authority),
    );
    let state = crate::responses::v2::ResponsesV2State::new(
        state.agent_page_origin.clone(),
        commands,
        reads,
    );
    let response = durable_read_scope(stream_pages::open(
        state,
        held,
        receipt,
        None,
        ObservationFailures::new(None, true, None),
        false,
    ))
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(access.calls.swap(0, Ordering::SeqCst), 1);
    let mut body = response.into_body().into_data_stream();
    let first = body.next().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&first).contains("response.created"));
    let initial = access.calls.swap(0, Ordering::SeqCst);
    let second = body.next().await.unwrap().unwrap();
    assert!(!second.is_empty());
    // The initial command, two source checks and the first release. A buffered
    // frame must still have its own fresh check after consumer backpressure.
    assert_eq!((initial, access.calls.load(Ordering::SeqCst)), (4, 1));
}

#[tokio::test]
async fn public_retrieve_preserves_indexed_bounded_and_complete_legacy_bytes() {
    let mut kinds = beginning();
    kinds.extend([
        message("answer"),
        tool("call", "running"),
        output("call", "output"),
        update("call", "completed"),
        AgentLogKind::TurnCompleted { turn_sequence: 4 },
    ]);
    let f = make_bound(kinds).await;
    let (state, receipt) = state(&f).await;
    authorize(&f, true).await;
    let path = format!(
        "/api/v2/responses/{}",
        receipt.response_id.unwrap().as_str()
    );
    for caller in ["owner-a", "reader"] {
        let mut expected = None;
        for mode in ["indexed", "bounded", "complete"] {
            let mut state = state.clone();
            if mode != "indexed" {
                state.reads = f.reads.with_response_logs(Some(Arc::new(Legacy {
                    indexed: f.source.clone(),
                    bounded: mode == "bounded",
                    switch: AtomicBool::new(false),
                })));
            }
            let (status, body) = read_json(
                &crate::responses::v2::router(state),
                Method::GET,
                &path,
                caller,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{mode}: {body}");
            let bytes = serde_json::to_vec(&body).unwrap();
            if let Some(expected) = &expected {
                assert_eq!(&bytes, expected, "{caller} {mode}");
            } else {
                expected = Some(bytes);
            }
        }
    }
}

#[tokio::test]
async fn public_retrieve_keeps_indexed_pagination_refusal() {
    let mut kinds = beginning();
    kinds.extend((0..12).map(|_| message(&"x".repeat(400_000))));
    kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 4 });
    let f = make_bound(kinds).await;
    let (state, receipt) = state(&f).await;
    let path = format!(
        "/api/v2/responses/{}",
        receipt.response_id.unwrap().as_str()
    );
    let (status, body) = read_json(
        &crate::responses::v2::router(state),
        Method::GET,
        &path,
        "owner-a",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "response_pagination_required");
}

#[tokio::test]
async fn legacy_stream_refuses_an_indexed_format_change_at_its_original_cursor() {
    let mut kinds = beginning();
    kinds.push(message("partial answer"));
    let f = make_bound(kinds).await;
    let (mut state, receipt) = state(&f).await;
    let source = Arc::new(Legacy {
        indexed: f.source.clone(),
        bounded: true,
        switch: AtomicBool::new(false),
    });
    state.reads = f.reads.with_response_logs(Some(source.clone()));
    let held = state
        .reads
        .authorize_event_stream(&context("owner-a"), None, &f.agent.id)
        .await
        .unwrap();
    let response = crate::responses::v2::stream::open(
        state,
        held,
        receipt,
        None,
        Some(true),
        crate::responses::v2::read_cycle::ObservationFailures::new(None, false, None),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    source.switch.store(true, Ordering::SeqCst);
    let bytes = tokio::time::timeout(
        Duration::from_secs(2),
        axum::body::to_bytes(response.into_body(), 100_000),
    )
    .await
    .unwrap()
    .unwrap();
    let frames = events(&bytes);
    assert_eq!(
        frames.last().unwrap()["code"],
        "response_observation_unavailable"
    );
    assert!(!frames
        .iter()
        .any(|frame| frame["type"] == "response.completed"));
}

mod reader_views;
