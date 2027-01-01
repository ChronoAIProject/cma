use super::*;
use axum::{body::BodyDataStream, http::Method};
use serde_json::{json, Value};

const REPLY: &str = "Buffered qualification text.";

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn review_park_stops_already_buffered_response_frames() {
    for (indexed, paged) in [(false, false), (false, true), (true, true)] {
        tokio::time::timeout(Duration::from_secs(30), exercise_park(indexed, paged))
            .await
            .expect("disposable fixture did not settle");
    }
}

async fn exercise_park(indexed: bool, paged: bool) {
    let (client, name) = database("response_buffered_park").await;
    let (store, agent, _, execution, authority, sends) = composed_with_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        Some((100, true)),
    )
    .await;
    let reader = Arc::new((*store).clone().with_bounded_response_reads(true));
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let reads = AgentReadService::new(reader.clone(), Arc::new(NoResources))
        .with_resource_access(access.clone())
        .with_response_logs(reader.response_log_reader());
    let app = layer1_public::responses::v2::router(
        layer1_public::responses::v2::ResponsesV2State::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            AgentCommandService::new(store.clone(), access, authority),
            reads,
        )
        .with_paged_events(paged),
    );
    let post = app
        .clone()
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
    drop(post);
    AgentCommandWorker::new(store.clone(), execution, "buffered-park-fixture".into())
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
        store.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        true,
    );
    let mut assembly = AgentMessageAssembly::default();
    recorder
        .record_update(
            &agent.id,
            1,
            &mut assembly,
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::from(REPLY)).message_id(MessageId::new("reply")),
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();

    let (before, parked) = store
        .get_command_for_read(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert!(!parked);
    assert_eq!(before.status, AgentResponseStatus::InProgress);
    let path = format!("/api/v2/responses/{response_id}/events");
    let open = || {
        app.clone()
            .oneshot(request(&agent, Method::GET, &path, None))
    };
    let control = open().await.unwrap();
    let subject = open().await.unwrap();
    assert_eq!(control.status(), StatusCode::OK);
    assert_eq!(subject.status(), StatusCode::OK);
    let mut control = control.into_body().into_data_stream();
    let mut subject = subject.into_body().into_data_stream();

    for (id, kind) in [
        (0, "response.created"),
        (1, "response.in_progress"),
        (2, "response.output_item.added"),
        (3, "response.content_part.added"),
    ] {
        let (seen, frame) = read_event(&mut subject).await;
        assert_eq!(seen, Some(id));
        assert_eq!(frame["type"], kind);
        assert_eq!(read_event(&mut control).await, (seen, frame));
    }
    let (control_next, frame) = read_event(&mut control).await;
    assert_eq!(control_next, Some(4));
    assert_eq!(frame["type"], "response.output_text.delta");
    assert_eq!(frame["delta"], REPLY);
    drop(control);

    // The subject is paused between frames of the same output page.
    crate::store::agent_commands::reconcile_park::publish_fixture_review_park(&store, &command_id)
        .await;
    assert_eq!(
        store.get_command_for_read(&command_id).await.unwrap(),
        Some((before, true)),
    );
    let (error_id, problem) = read_event(&mut subject).await;
    assert_eq!(error_id, None);
    assert_eq!(problem["type"], "error");
    assert_eq!(problem["code"], "response_review_required");
    assert_eq!(problem["sequence_number"], 4);
    assert!(tokio::time::timeout(Duration::from_secs(5), subject.next())
        .await
        .unwrap()
        .is_none());

    let mut resume = request(&agent, Method::GET, &path, None);
    resume
        .headers_mut()
        .insert("last-event-id", "3".parse().unwrap());
    let resumed = app.oneshot(resume).await.unwrap();
    assert_eq!(resumed.status(), StatusCode::CONFLICT);
    let body = to_bytes(resumed.into_body(), 4096).await.unwrap();
    let resume_problem: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(resume_problem["error"]["code"], "response_review_required");
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    println!(
        "indexed={indexed} paged={paged} last_durable_id=3 healthy_next_id=4 buffered_text=true park=invalid_evidence review_error_count=1 error_has_id=false stream_closed=true resume_http=409 dispatches=1"
    );
    client.database(&name).drop().await.unwrap();
}

async fn read_event(body: &mut BodyDataStream) -> (Option<u64>, Value) {
    let bytes = tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .unwrap()
        .expect("stream closed before event")
        .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    let id = text
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .map(|id| id.parse().unwrap());
    let data = text
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap();
    (id, serde_json::from_str(data).unwrap())
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn owner_discovers_parked_commands_without_a_live_binding() {
    use crate::store::agent_commands::{command_review, reconcile_park, records};
    use mongodb::bson::Bson;

    let (client, name) = database("command_review_page").await;
    let (store, agent, _, execution, authority, sends) = composed_with_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        None,
    )
    .await;
    let database = client.database(&name);
    assert!(
        crate::store::migrations::index_inventory::strict_pending_if_present(
            &database,
            "agent_commands",
            &command_review::index(),
        )
        .await
        .unwrap()
        .unwrap()
        .is_empty()
    );
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let reads = AgentReadService::new(store.clone(), Arc::new(NoResources))
        .with_resource_access(access.clone());
    let app =
        layer1_public::responses::v2::router(layer1_public::responses::v2::ResponsesV2State::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            AgentCommandService::new(store.clone(), access, authority),
            reads,
        ));
    let post = app
        .clone()
        .oneshot(request(
            &agent,
            Method::POST,
            "/api/v2/responses",
            Some(json!({"conversation":agent.id, "input":"question","stream":true})),
        ))
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::OK);
    let id = AgentCommandId(post.headers()["x-cma-command-id"].to_str().unwrap().into());
    drop(post);
    AgentCommandWorker::new(store.clone(), execution, "review-page-fixture".into())
        .unwrap()
        .run_one(&id)
        .await
        .unwrap();
    reconcile_park::publish_fixture_review_park(&store, &id).await;

    let collection = database.collection::<Document>("agent_commands");
    let original = collection
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let before = records::read(&original).unwrap();
    let marker = original
        .get_document(cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER)
        .unwrap();
    let mut variants = Vec::new();
    let base = 9_007_199_254_740_992_u64;
    for offset in 0..3 {
        let mut candidate = before.clone();
        let command = AgentCommandId(format!("cmd_review_{offset}"));
        candidate.receipt.envelope.command_id = command.clone();
        candidate.receipt.response_id = Some(layer2_core::ids::AgentResponseId(format!(
            "resp_review_{offset}"
        )));
        candidate.receipt.agent_order = base + offset;
        candidate.key_sha256 = format!("{offset:064x}");
        candidate.work.dispatch.as_mut().unwrap().claim.command_id = command.clone();
        if let Some(lease) = &mut candidate.work.lease {
            lease.claim.command_id = command;
        }
        let mut row = records::document(&candidate).unwrap();
        let mut marker = marker.clone();
        match offset {
            0 => {
                marker.remove("operation_sequence");
            }
            1 => {
                marker.insert("operation_sequence", Bson::Int64(i64::MAX));
            }
            _ => {}
        }
        row.insert(
            cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER,
            marker,
        );
        variants.push(row);
    }
    collection.insert_many(&variants).await.unwrap();
    // Park discovery uses the receipt and marker in the ledger, even when history has no turn.
    database
        .collection::<Document>("agent_log")
        .delete_many(doc! {"agent_id": agent.id.as_str()})
        .await
        .unwrap();
    let read = |after: u64| {
        let path = format!(
            "/api/v2/agents/{}/command-reviews?after={after}&limit=1",
            agent.id.as_str()
        );
        app.clone()
            .oneshot(request(&agent, Method::GET, &path, None))
    };
    // Reopen over a populated ledger left by a version without the review index.
    collection.drop_index(command_review::INDEX).await.unwrap();
    assert_eq!(
        read(base - 1).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (first, second) = tokio::join!(
        MongoSandboxStore::open(&client, &name),
        MongoSandboxStore::open(&client, &name),
    );
    first.unwrap();
    second.unwrap();
    assert!(
        crate::store::migrations::index_inventory::strict_pending_if_present(
            &database,
            "agent_commands",
            &command_review::index(),
        )
        .await
        .unwrap()
        .unwrap()
        .is_empty()
    );

    for (after, next) in [(base - 1, base), (base, base + 1)] {
        let found = read(after).await.unwrap();
        assert_eq!(found.status(), StatusCode::OK);
        assert_eq!(found.headers()["cache-control"], "private, no-store");
        let body: Value =
            serde_json::from_slice(&to_bytes(found.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["data"], json!([]));
        assert_eq!(body["next_after"], next.to_string());
    }
    let found = read(base + 1).await.unwrap();
    assert_eq!(found.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(found.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(
        body["data"],
        json!([{"command_id":"cmd_review_2","response_id":"resp_review_2","status":"in_progress","delivery":"write_confirmed","review_required":true}])
    );
    assert!(body["next_after"].is_null());

    let mut foreign = agent.clone();
    foreign.owner = layer2_core::SubjectId("wrong-owner".into());
    let path = format!("/api/v2/agents/{}/command-reviews", agent.id.as_str());
    let denied = app
        .oneshot(request(&foreign, Method::GET, &path, None))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    let error: Value =
        serde_json::from_slice(&to_bytes(denied.into_body(), 4096).await.unwrap()).unwrap();
    assert!(error.get("data").is_none());
    assert!(error.get("next_after").is_none());
    let actual = collection
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(actual, original);
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    database.drop().await.unwrap();
}
